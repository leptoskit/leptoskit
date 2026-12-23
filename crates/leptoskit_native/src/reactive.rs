//! Values that follow a signal instead of being rebuilt with the tree.
//!
//! An [`Element`](crate::Element) is a description. Rebuilding it is the right
//! shape for a screen replaced wholesale, and the wrong shape for a value that
//! changes in place: rebuilding a thousand labels to change a hundred of them
//! costs the interpreter work of all thousand. A binding
//! ([`Text`](crate::components::Text) with a closure, [`Element::background`])
//! rewrites that one node. [`For`] and [`Show`] rebuild only their own
//! children when the list or the condition changes.
//!
//! [`Element::text_from`](crate::Element::text_from) and
//! [`Element::background_from`](crate::Element::background_from) bind one
//! element's value to a closure that reads a [`RwSignal`]. The host keeps the
//! node; a refresh reads again the bindings whose signals changed, sends the
//! nodes whose value actually changed, and commits once. The change is
//! proportional to the nodes that changed, and the application writes its
//! state the way it does on the web. A binding follows the signals it reads:
//! state kept outside one reaches the screen when the view is built again.

#![allow(
	clippy::missing_const_for_thread_local,
	reason = "the initializer is already const; Clippy reports a false positive on Linux"
)]

use std::cell::Cell;
use std::fmt;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::Arc;

pub use leptoskit_reactive::ArcMemo;
pub use leptoskit_reactive::ArcReadSignal;
pub use leptoskit_reactive::ArcRwSignal;
pub use leptoskit_reactive::ArcTrigger;
pub use leptoskit_reactive::ArcWriteSignal;
pub use leptoskit_reactive::Dispose;
pub use leptoskit_reactive::Effect;
pub use leptoskit_reactive::Get;
pub use leptoskit_reactive::GetUntracked;
pub use leptoskit_reactive::GetValue;
pub use leptoskit_reactive::Memo;
pub use leptoskit_reactive::Notify;
pub use leptoskit_reactive::Owner;
pub use leptoskit_reactive::ReadSignal;
pub use leptoskit_reactive::RenderEffect;
pub use leptoskit_reactive::RwSignal;
pub use leptoskit_reactive::Set;
pub use leptoskit_reactive::SetValue;
pub use leptoskit_reactive::Signal;
pub use leptoskit_reactive::StoredValue;
pub use leptoskit_reactive::Track;
pub use leptoskit_reactive::Trigger;
pub use leptoskit_reactive::Update;
pub use leptoskit_reactive::UpdateValue;
pub use leptoskit_reactive::With;
pub use leptoskit_reactive::WithUntracked;
pub use leptoskit_reactive::WithValue;
pub use leptoskit_reactive::WriteSignal;
pub use leptoskit_reactive::batch;
pub use leptoskit_reactive::expect_context;
pub use leptoskit_reactive::on_cleanup;
pub use leptoskit_reactive::provide_context;
pub use leptoskit_reactive::signal;
pub use leptoskit_reactive::untrack;
pub use leptoskit_reactive::use_context;

use crate::Element;
use crate::props::Color;
use crate::remember::RegionPlace;
use crate::remember::in_row;

thread_local! {
	/// How many render scopes that will immediately evaluate `For`/`Show`
	/// regions themselves are on the stack, so `region_element` skips its
	/// eager fallback evaluation and avoids building every row twice.
	static DEFER_REGIONS: Cell<u32> = const { Cell::new(0) };
}

/// Runs `build` while deferring eager `For`/`Show` region evaluation.
///
/// Renderers that evaluate `element.region` themselves (the native guest tree
/// and the web renderer) wrap tree construction in this scope so each region
/// builds its children once instead of twice.
#[doc(hidden)]
pub fn defer_regions_scope<T>(build: impl FnOnce() -> T) -> T {
	DEFER_REGIONS.with(|depth| depth.set(depth.get().saturating_add(1)));
	let value = build();
	DEFER_REGIONS.with(|depth| depth.set(depth.get().saturating_sub(1)));
	value
}

/// Runs `build` as a guest render, so regions defer evaluation until the
/// guest tree subscribes them.
///
/// Only the guest runtime calls it. A non-guest build has no guest modules, so
/// the function looks unused there.
#[cfg_attr(
	not(all(feature = "guest", any(target_arch = "wasm32", test))),
	allow(dead_code, reason = "only the wasm guest runtime calls this")
)]
pub(crate) fn guest_render_scope<T>(build: impl FnOnce() -> T) -> T {
	DEFER_REGIONS.with(|depth| depth.set(depth.get().saturating_add(1)));
	let value = build();
	DEFER_REGIONS.with(|depth| depth.set(depth.get().saturating_sub(1)));
	value
}

/// The value of a binding when its element is built.
///
/// The read is untracked: each renderer subscribes the bound node itself (the
/// guest refreshes its bindings, the web renderer rewrites the node), so the
/// screen subscribes only to signals it reads directly, and changing a label
/// does not rebuild the screen around it.
pub(crate) fn read_binding<T>(binding: &Binding<T>) -> T {
	untrack(|| binding.read())
}

/// A value read from application state on demand.
///
/// The closure reads the signals it needs, so a node bound to it changes when
/// those signals do, without the element tree being rebuilt.
pub struct Binding<T>(Arc<dyn Fn() -> T + Send + Sync>);

impl<T> Binding<T> {
	/// Binds a value to `read`.
	pub fn new(read: impl Fn() -> T + Send + Sync + 'static) -> Self {
		Self(Arc::new(read))
	}

	/// The current value.
	pub fn read(&self) -> T {
		(self.0)()
	}

	/// Whether `other` is this binding, rather than one made by another
	/// build of the same element.
	#[must_use]
	pub fn same(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.0, &other.0)
	}
}

impl<T> Clone for Binding<T> {
	fn clone(&self) -> Self {
		Self(Arc::clone(&self.0))
	}
}

impl<T> fmt::Debug for Binding<T>
where
	T: fmt::Debug,
{
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("Binding").field(&self.read()).finish()
	}
}

fn same_opt<T>(left: Option<&Binding<T>>, right: Option<&Binding<T>>) -> bool {
	match (left, right) {
		(Some(left), Some(right)) => left.same(right),
		(None, None) => true,
		_ => false,
	}
}

/// One snapshot of the values read from a node's [`Bindings`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoundValues {
	/// Bound text content.
	pub text: Option<String>,
	/// Bound background colour.
	pub background: Option<Color>,
	/// Bound foreground/text colour.
	pub color: Option<Color>,
	/// Bound opacity (`0.0..=1.0`).
	pub opacity: Option<f32>,
	/// Bound control value.
	pub value: Option<String>,
	/// Bound control checked state.
	pub checked: Option<bool>,
	/// Bound enabled state.
	pub enabled: Option<bool>,
	/// Bound hidden (`aria-hidden` / display visibility) state.
	pub hidden: Option<bool>,
}

/// What an element reads from application state instead of from the tree it
/// was built in.
#[derive(Clone, Debug, Default)]
pub struct Bindings {
	/// The text the element shows.
	pub text: Option<Binding<String>>,
	/// The element's background colour.
	pub background: Option<Binding<Color>>,
	/// The element's foreground colour.
	pub color: Option<Binding<Color>>,
	/// The element's opacity (`0.0..=1.0`).
	pub opacity: Option<Binding<f32>>,
	/// The element's control value.
	pub value: Option<Binding<String>>,
	/// The element's control checked state.
	pub checked: Option<Binding<bool>>,
	/// Whether the element is enabled.
	pub enabled: Option<Binding<bool>>,
	/// Whether the element is hidden.
	pub hidden: Option<Binding<bool>>,
}

impl Bindings {
	/// An empty binding set shared by unbound elements.
	pub const EMPTY: Self = Self {
		text: None,
		background: None,
		color: None,
		opacity: None,
		value: None,
		checked: None,
		enabled: None,
		hidden: None,
	};

	/// Whether nothing is bound.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.text.is_none()
			&& self.background.is_none()
			&& self.color.is_none()
			&& self.opacity.is_none()
			&& self.value.is_none()
			&& self.checked.is_none()
			&& self.enabled.is_none()
			&& self.hidden.is_none()
	}

	/// Whether `other` holds the exact same binding closures as `self`.
	#[must_use]
	pub fn same(&self, other: &Self) -> bool {
		same_opt(self.text.as_ref(), other.text.as_ref())
			&& same_opt(self.background.as_ref(), other.background.as_ref())
			&& same_opt(self.color.as_ref(), other.color.as_ref())
			&& same_opt(self.opacity.as_ref(), other.opacity.as_ref())
			&& same_opt(self.value.as_ref(), other.value.as_ref())
			&& same_opt(self.checked.as_ref(), other.checked.as_ref())
			&& same_opt(self.enabled.as_ref(), other.enabled.as_ref())
			&& same_opt(self.hidden.as_ref(), other.hidden.as_ref())
	}

	/// Reads every active binding once, tracking any reactive signals they read.
	#[must_use]
	pub fn read_all(&self) -> BoundValues {
		BoundValues {
			text: self.text.as_ref().map(Binding::read),
			background: self.background.as_ref().map(Binding::read),
			color: self.color.as_ref().map(Binding::read),
			opacity: self.opacity.as_ref().map(Binding::read),
			value: self.value.as_ref().map(Binding::read),
			checked: self.checked.as_ref().map(Binding::read),
			enabled: self.enabled.as_ref().map(Binding::read),
			hidden: self.hidden.as_ref().map(Binding::read),
		}
	}
}

/// What a [`Region`] runs to build its children, each with the key it is
/// reused by.
pub(crate) type RegionRender = Arc<Box<dyn Fn() -> Vec<(u64, Element)> + Send + Sync>>;

/// A container whose children are rebuilt when the signals `render` reads
/// change. The guest and web renderers patch that container directly; the rest
/// of the screen stays untouched.
///
/// The closure sits behind one more box so that the region is a thin
/// pointer: every element has room for one, and a wide pointer would make
/// each element 8 bytes larger.
#[doc(hidden)]
#[derive(Clone)]
pub struct Region {
	render: RegionRender,
}

impl Region {
	fn new(render: impl Fn() -> Vec<(u64, Element)> + Send + Sync + 'static) -> Self {
		Self {
			render: Arc::new(Box::new(render)),
		}
	}

	/// The container's current children, each with the key it is reused by.
	#[must_use]
	pub fn render(&self) -> Vec<(u64, Element)> {
		(self.render)()
	}

	/// Whether `other` refers to the exact same region closure as `self`.
	#[must_use]
	pub fn same(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.render, &other.render)
	}

	/// The closure, for the guest subscription that re-runs it.
	///
	/// Only the guest runtime calls it. A non-guest build has no guest modules,
	/// so the method looks unused there.
	#[cfg_attr(
		not(all(feature = "guest", any(target_arch = "wasm32", test))),
		allow(dead_code, reason = "only the wasm guest runtime calls this")
	)]
	pub(crate) fn into_render(self) -> RegionRender {
		self.render
	}
}

/// A stable identity for one child of [`For`].
pub(crate) fn hash_key<K: Hash + ?Sized>(key: &K) -> u64 {
	let mut hasher = crate::hash::FastHasher::default();
	key.hash(&mut hasher);
	hasher.finish()
}

/// An element whose children come from `render`, filled once up front when
/// outside a deferring renderer so direct inspection still sees the first
/// value.
///
/// The region keeps what its children remember at the caller's place in the
/// screen, so every public function that makes one tracks its caller.
#[track_caller]
fn region_element(render: impl Fn() -> Vec<(u64, Element)> + Send + Sync + 'static) -> Element {
	let place = RegionPlace::here();
	let region = Region::new(move || place.build(&render));
	let mut element = Element::view();

	if DEFER_REGIONS.with(Cell::get) == 0 {
		let initial = untrack(|| region.render());
		element.children = initial.into_iter().map(|(_, child)| child).collect();
	}

	element.set_region(region);
	element
}

/// Renders one child per item, and rebuilds only this list when `each` changes.
///
/// `key` names an item across updates, so an item that stays keeps its node:
/// appending a row does not recreate the rows above it. The view closure runs
/// again for the items whose identity changed. A value that changes inside an
/// item — a label bound with [`Text`](crate::components::Text) — does not
/// rebuild the list at all.
///
/// ```
/// use leptoskit_native::Element;
/// use leptoskit_native::reactive::For;
///
/// let list = For(
/// 	|| vec!["red".to_owned(), "blue".to_owned()],
/// 	|colour| colour.clone(),
/// 	|colour| Element::text(colour),
/// );
/// assert_eq!(list.children.len(), 2);
/// ```
#[allow(non_snake_case)]
#[must_use]
#[track_caller]
pub fn For<T, K, KF, VF>(
	each: impl Fn() -> Vec<T> + Send + Sync + 'static,
	key: KF,
	view: VF,
) -> Element
where
	T: Clone + Send + Sync + 'static,
	K: Hash + 'static,
	KF: Fn(&T) -> K + Send + Sync + 'static,
	VF: Fn(T) -> Element + Send + Sync + 'static,
{
	let each = Arc::new(each);
	let key = Arc::new(key);

	let view = Arc::new(view);
	region_element(move || {
		each()
			.into_iter()
			.map(|item| {
				let id = hash_key(&key(&item));
				(id, in_row(id, || view(item)))
			})
			.collect()
	})
}

/// Renders `view` while `when` is true, and nothing otherwise.
///
/// The condition is read as a signal. Changing it replaces this container's
/// child and leaves the rest of the screen where it was. A screen that reads
/// the same condition itself, and returns a different tree, still rebuilds
/// the whole screen.
///
/// ```
/// use leptoskit_native::Element;
/// use leptoskit_native::reactive::Show;
///
/// assert_eq!(Show(|| true, || Element::text("on")).children.len(), 1);
/// assert!(Show(|| false, || Element::text("on")).children.is_empty());
/// ```
#[allow(non_snake_case)]
#[must_use]
#[track_caller]
pub fn Show<W, VF>(when: W, view: VF) -> Element
where
	W: Fn() -> bool + Send + Sync + 'static,
	VF: Fn() -> Element + Send + Sync + 'static,
{
	let when = Arc::new(when);
	let view = Arc::new(view);
	region_element(move || {
		if when() {
			vec![(1, view())]
		} else {
			Vec::new()
		}
	})
}

/// Renders `view` when it returns `Ok`, or `fallback(error)` when it returns `Err`.
///
/// Unlike panic-catching error boundaries — which abort on `wasm32` where
/// `panic = "abort"` is required — `ErrorBoundary` is fallible by construction
/// and works identically across web, native, and Wasm guests. Because it is
/// backed by a reactive region, changing a signal read inside `view`
/// automatically recovers back to `Ok` without rebuilding the surrounding
/// screen.
///
/// ```
/// use leptoskit_native::Element;
/// use leptoskit_native::reactive::ErrorBoundary;
///
/// let ok = ErrorBoundary(
/// 	|| Ok::<_, &'static str>(Element::text("loaded")),
/// 	|err| Element::text(err),
/// );
/// assert_eq!(ok.children[0].props.text.as_deref(), Some("loaded"));
///
/// let err = ErrorBoundary(
/// 	|| Err::<Element, _>("network offline"),
/// 	|msg| Element::text(format!("Error: {msg}")),
/// );
/// assert_eq!(
/// 	err.children[0].props.text.as_deref(),
/// 	Some("Error: network offline")
/// );
/// ```
#[allow(non_snake_case)]
#[must_use]
#[track_caller]
pub fn ErrorBoundary<E, VF, FF>(view: VF, fallback: FF) -> Element
where
	E: 'static,
	VF: Fn() -> Result<Element, E> + Send + Sync + 'static,
	FF: Fn(E) -> Element + Send + Sync + 'static,
{
	let view = Arc::new(view);
	let fallback = Arc::new(fallback);
	region_element(move || match view() {
		Ok(element) => vec![(1, element)],
		Err(error) => vec![(2, fallback(error))],
	})
}

/// Renders `view` once it yields `Some(element)`, showing `fallback` while it
/// yields `None`.
///
/// Pairs naturally with signals, `leptoskit_query` handles, and lazy modules:
/// when the tracked state transitions from pending (`None`) to ready
/// (`Some(el)`), only this region swaps its child on both web and native.
///
/// ```
/// use leptoskit_native::Element;
/// use leptoskit_native::reactive::Suspense;
///
/// let loading = Suspense(|| Element::text("Loading..."), || None);
/// assert_eq!(
/// 	loading.children[0].props.text.as_deref(),
/// 	Some("Loading...")
/// );
///
/// let ready = Suspense(
/// 	|| Element::text("Loading..."),
/// 	|| Some(Element::text("Ready")),
/// );
/// assert_eq!(ready.children[0].props.text.as_deref(), Some("Ready"));
/// ```
#[allow(non_snake_case)]
#[must_use]
#[track_caller]
pub fn Suspense<FF, VF>(fallback: FF, view: VF) -> Element
where
	FF: Fn() -> Element + Send + Sync + 'static,
	VF: Fn() -> Option<Element> + Send + Sync + 'static,
{
	let fallback = Arc::new(fallback);
	let view = Arc::new(view);
	region_element(move || match view() {
		Some(element) => vec![(1, element)],
		None => vec![(2, fallback())],
	})
}

/// Wraps a subtree in scoped CSS custom property overrides (`ThemeOverrides`).
///
/// On the web, the container emits inline CSS custom properties (`--name: …;`)
/// that cascade naturally to descendants. On native surfaces, the overrides
/// push onto [`Theme`](crate::Theme)'s panic-safe scope stack while resolving
/// the subtree, so `bg-[var(--brand)]` and semantic light/dark tokens resolve
/// locally without mutating the global theme.
///
/// ```
/// use leptoskit_native::Color;
/// use leptoskit_native::ThemeOverrides;
/// use leptoskit_native::ThemeScope;
/// use leptoskit_native::components::View;
///
/// let scoped = ThemeScope(
/// 	ThemeOverrides::new().color("brand", Color::rgba(0x25, 0x63, 0xeb, 0xff)),
/// 	View().class("bg-[var(--brand)]"),
/// );
/// assert!(scoped.props.theme_vars.is_some());
/// ```
#[allow(non_snake_case)]
#[must_use]
pub fn ThemeScope(
	overrides: impl std::borrow::Borrow<crate::ThemeOverrides>,
	child: Element,
) -> Element {
	let vars = overrides.borrow().to_css_vars();
	let mut wrapper = Element::view().child(child);
	if !vars.is_empty() {
		wrapper.props.theme_vars = Some(vars);
	}
	wrapper
}
