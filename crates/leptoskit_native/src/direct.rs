//! Direct-native host runtime: renders a Rust view directly onto a
//! [`NativeSurface`] without a WebAssembly interpreter, AOT runtime, or wire
//! serialization boundary.
//!
//! Apps that do not require over-the-air Wasm code push — including iOS apps,
//! where the platform forbids runtime executable memory — can link their view
//! crate straight into the native binary and run it through [`DirectHost`].
//! Event handlers execute directly as native Rust closures, [`remember`] keeps
//! screen-local state across rebuilds, reactive signals and regions trigger
//! updates on [`DirectHost::dispatch`] and [`DirectHost::flush`], and
//! [`Element::memo`] subtrees skip both element construction and surface
//! reconciliation when their dependencies have not changed.
//!
//! [`remember`]: crate::remember::remember

#![allow(
	clippy::missing_const_for_thread_local,
	reason = "the initializers are already const; Clippy reports a false positive on Linux"
)]

use std::cell::Cell;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use leptoskit_reactive::Owner;
use leptoskit_reactive::graph::AnySource;
use leptoskit_reactive::graph::AnySubscriber;
use leptoskit_reactive::graph::ReactiveNode;
use leptoskit_reactive::graph::SourceSet;
use leptoskit_reactive::graph::Subscriber;
use leptoskit_reactive::graph::ToAnySubscriber;
use leptoskit_reactive::sync::Mutex;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Rect;

use crate::Appearance;
use crate::ControlTreeError;
use crate::Element;
use crate::EventOutcome;
use crate::HeadlessBackend;
use crate::HoverTracking;
use crate::Mutation;
use crate::NativeBackend;
use crate::NativeEvent;
use crate::NativeSurface;
use crate::reactive::BoundValues;
use crate::remember::ScreenState;

/// Maximum consecutive `on_layout` feedback passes per commit, matching
/// `leptoskit_wasm` so a buggy handler cannot loop forever.
const MAX_LAYOUT_FEEDBACK: u8 = 4;

thread_local! {
	static VIEWPORT: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
	static UNCHANGED: Cell<bool> = const { Cell::new(false) };
}

/// The active [`DirectHost`]'s viewport `(width, height)` in layout units,
/// during view renders and event dispatch.
///
/// Mirrors `guest::viewport()` so portable screens that decide how many rows
/// to render from the viewport height share one implementation across Wasm
/// guests and direct-native hosts.
#[must_use]
pub fn viewport() -> Option<(f32, f32)> {
	VIEWPORT.get()
}

/// Tells the running [`DirectHost`] that the current event handler changed
/// nothing visible, so a plain-value view skips rebuilding after this event.
///
/// Mirrors `guest::unchanged()`. A signal the handler wrote still triggers a
/// rebuild, and calling [`DirectHost::render`] still renders.
pub fn unchanged() {
	UNCHANGED.set(true);
}

struct ViewportGuard(Option<(f32, f32)>);

impl ViewportGuard {
	fn enter(size: Option<(f32, f32)>) -> Self {
		let previous = VIEWPORT.replace(size);
		Self(previous)
	}
}

impl Drop for ViewportGuard {
	fn drop(&mut self) {
		VIEWPORT.set(self.0);
	}
}

struct UnchangedGuard(bool);

impl UnchangedGuard {
	fn enter() -> Self {
		let previous = UNCHANGED.replace(false);
		Self(previous)
	}

	fn finish(self) -> bool {
		let value = UNCHANGED.replace(false);
		drop(self);
		value
	}
}

impl Drop for UnchangedGuard {
	fn drop(&mut self) {
		UNCHANGED.set(self.0);
	}
}

/// Per-host reactive observer tracking signals read during a direct view build
/// (both direct signal reads and bindings/regions attached to elements).
struct DirtyProbe {
	tracked: AtomicBool,
	dirty: AtomicBool,
	sources: Mutex<SourceSet>,
	this: AnySubscriber,
}

impl DirtyProbe {
	fn new() -> Arc<Self> {
		Arc::new_cyclic(|weak: &Weak<Self>| {
			let subscriber = AnySubscriber(
				weak.as_ptr() as usize,
				Weak::clone(weak) as Weak<dyn Subscriber + Send + Sync>,
			);
			Self {
				tracked: AtomicBool::new(false),
				dirty: AtomicBool::new(false),
				sources: Mutex::new(SourceSet::default()),
				this: subscriber,
			}
		})
	}

	fn clear(&self) {
		let sources = self.sources.lock().take();

		for source in sources {
			source.remove_subscriber(&self.this);
		}
	}

	fn take_dirty(&self) -> bool {
		self.dirty.swap(false, Ordering::Relaxed)
	}
}

impl ToAnySubscriber for DirtyProbe {
	fn to_any_subscriber(&self) -> AnySubscriber {
		self.this.clone()
	}
}

impl ReactiveNode for DirtyProbe {
	fn mark_dirty(&self) {
		self.dirty.store(true, Ordering::Relaxed);
	}

	fn mark_check(&self) {
		self.dirty.store(true, Ordering::Relaxed);
	}

	fn mark_subscribers_check(&self) {}

	fn update_if_necessary(&self) -> bool {
		false
	}
}

impl Subscriber for DirtyProbe {
	fn add_source(&self, source: AnySource) {
		self.tracked.store(true, Ordering::Relaxed);
		self.sources.lock().insert(source);
	}

	fn clear_sources(&self, _subscriber: &AnySubscriber) {
		self.clear();
	}
}

/// Runs a native Rust view directly on a [`NativeSurface`] without Wasm.
pub struct DirectHost<B: NativeBackend> {
	surface: NativeSurface<B>,
	owner: Owner,
	state: ScreenState,
	probe: Arc<DirtyProbe>,
	view: Box<dyn FnMut() -> Element>,
	started: bool,
	root_tracked: bool,
	sent_appearance: Option<Appearance>,
	layout_depth: u8,
}

impl DirectHost<HeadlessBackend> {
	/// A direct host over the recording [`HeadlessBackend`], for tests and
	/// benchmarks.
	#[must_use]
	pub fn headless(view: impl FnMut() -> Element + 'static) -> Self {
		Self::new(HeadlessBackend::new(), view)
	}

	/// Drains committed backend mutations since the last call.
	pub fn take_mutations(&mut self) -> Vec<Mutation> {
		self.surface.backend_mut().take_log()
	}
}

impl<B: NativeBackend> DirectHost<B> {
	/// Creates a direct-native host owning `backend` and rendering `view`.
	#[must_use]
	pub fn new(backend: B, view: impl FnMut() -> Element + 'static) -> Self {
		let owner = Owner::new();
		let state = owner.with(|| {
			let state = ScreenState::new();
			state.provide();
			state
		});

		Self {
			surface: NativeSurface::new(backend),
			owner,
			state,
			probe: DirtyProbe::new(),
			view: Box::new(view),
			started: false,
			root_tracked: false,
			sent_appearance: None,
			layout_depth: 0,
		}
	}

	/// Sets the initial viewport and renders the first frame.
	pub fn start(&mut self, width: f32, height: f32) -> Result<(), ControlTreeError> {
		if width.is_finite() && height.is_finite() {
			self.surface.set_viewport(width.max(0.0), height.max(0.0));
		}

		self.started = true;
		self.render()
	}

	/// Updates the viewport size and re-renders when it changed after
	/// [`Self::start`].
	pub fn set_viewport(&mut self, width: f32, height: f32) -> Result<(), ControlTreeError> {
		if !width.is_finite() || !height.is_finite() {
			return Ok(());
		}

		let width = width.max(0.0);
		let height = height.max(0.0);
		let current = self.surface.viewport();
		let changed = (current.width - width).abs() > f32::EPSILON
			|| (current.height - height).abs() > f32::EPSILON;

		if !changed {
			return Ok(());
		}

		self.surface.set_viewport(width, height);

		if self.started {
			self.render()?;
		}

		Ok(())
	}

	/// Applies the device's dark mode setting.
	pub fn set_dark_mode(&mut self, dark: bool) {
		self.surface.set_dark_mode(dark);
	}

	/// Overrides the app's appearance choice (`Light`, `Dark`, or `System`).
	pub fn set_appearance(&mut self, appearance: Appearance) {
		self.surface.set_appearance(appearance);
	}

	/// Updates safe-area insets for `*-safe` padding utilities.
	pub fn set_safe_area(&mut self, insets: Rect<f32>) {
		self.surface.set_safe_area(insets);
	}

	/// Shows text at the size the person chose for their device; see
	/// [`NativeSurface::set_text_scale`].
	pub fn set_text_scale(&mut self, scale: crate::TextScale) {
		self.surface.set_text_scale(scale);
	}

	/// Refreshes the backend text measurer snapshot (e.g. after a DPI change).
	pub fn refresh_text_measurer(&mut self) {
		self.surface.refresh_text_measurer();
	}

	/// Mutates the underlying backend and refreshes the surface's cached text
	/// measurer.
	pub fn update_backend(&mut self, update: impl FnOnce(&mut B)) {
		update(self.surface.backend_mut());
		self.surface.refresh_text_measurer();
	}

	/// The underlying [`NativeSurface`].
	#[must_use]
	pub fn surface(&self) -> &NativeSurface<B> {
		&self.surface
	}

	/// Mutable access to the underlying [`NativeSurface`].
	pub fn surface_mut(&mut self) -> &mut NativeSurface<B> {
		&mut self.surface
	}

	/// The committed root node id, if rendered.
	#[must_use]
	pub fn root(&self) -> Option<NodeId> {
		self.surface.root()
	}

	/// The host's reactive owner, for creating signals bound to the screen's
	/// lifetime.
	#[must_use]
	pub fn owner(&self) -> &Owner {
		&self.owner
	}

	/// Whether a subscribed signal or app appearance changed since the last
	/// render.
	#[must_use]
	pub fn is_dirty(&self) -> bool {
		self.probe.dirty.load(Ordering::Relaxed)
			|| (self.started && crate::appearance::chosen() != self.sent_appearance)
	}

	/// Renders the view unconditionally and commits changes to the surface.
	pub fn render(&mut self) -> Result<(), ControlTreeError> {
		let viewport = self.current_viewport();
		let _viewport = ViewportGuard::enter(viewport);
		let can_memo = self.surface.can_keep_memos();

		if can_memo {
			crate::memo::begin(self.surface.collect_memos());
			let element = self.build_tree();
			crate::memo::close();

			let committed = self.surface.try_set_owned_root_with_memos(element);
			crate::memo::end();

			if !committed? {
				let full = self.build_tree();
				self.surface.try_set_owned_root(full)?;
			}
		} else {
			let element = self.build_tree();
			self.surface.try_set_owned_root(element)?;
		}

		self.dispatch_layout_changes()?;
		Ok(())
	}

	/// Re-renders only when a subscribed reactive signal or the chosen
	/// appearance changed since the last commit. Returns `Ok(true)` if a
	/// render occurred.
	pub fn flush(&mut self) -> Result<bool, ControlTreeError> {
		if !self.started {
			return Ok(false);
		}

		let dirty = self.probe.take_dirty();
		let appearance_changed = crate::appearance::chosen() != self.sent_appearance;

		if dirty || appearance_changed {
			self.render()?;
			return Ok(true);
		}

		Ok(false)
	}

	/// Dispatches a native event directly to committed handlers on `target`,
	/// then re-renders if reactive state, appearance, or plain view state
	/// changed.
	///
	/// Holding a control and resting the pointer on an element restyle them
	/// with their `active:` and `hover:` utilities without building the tree
	/// again.
	pub fn dispatch(
		&mut self,
		target: NodeId,
		event: &NativeEvent,
	) -> Result<EventOutcome, ControlTreeError> {
		if self.restyle(target, event) {
			return Ok(EventOutcome::Unhandled);
		}

		let viewport = self.current_viewport();
		let _viewport = ViewportGuard::enter(viewport);
		let unchanged = UnchangedGuard::enter();

		let outcome = self
			.owner
			.with(|| leptoskit_reactive::batch(|| self.surface.dispatch_event(target, event)));

		let handler_unchanged = unchanged.finish();
		let dirty = self.probe.take_dirty();
		let appearance_changed =
			self.started && crate::appearance::chosen() != self.sent_appearance;

		let should_render = self.started
			&& (dirty
				|| appearance_changed
				|| (!self.root_tracked && !handler_unchanged && outcome == EventOutcome::Handled));

		if should_render {
			self.render()?;
		}

		if matches!(event, NativeEvent::Scroll { .. }) {
			self.surface.follow_scroll(target);
		}

		Ok(outcome)
	}

	/// Restyles `target` for what the pointer does to it. Returns whether
	/// that is all the event is for, with no handler to run.
	fn restyle(&mut self, target: NodeId, event: &NativeEvent) -> bool {
		match *event {
			NativeEvent::PressIn => self.surface.press_in(target),
			NativeEvent::PressOut => self.surface.press_out(target),
			NativeEvent::Hover { entered } => {
				self.surface.hover(target, entered);

				return self.surface.is_alive(target)
					&& self.surface.props(target).tracks_hover == Some(HoverTracking::Style);
			}
			_ => return false,
		}

		true
	}

	fn current_viewport(&self) -> Option<(f32, f32)> {
		let size = self.surface.viewport();
		(size.width > 0.0 || size.height > 0.0).then_some((size.width, size.height))
	}

	fn build_tree(&mut self) -> Element {
		self.probe.clear();
		self.probe.tracked.store(false, Ordering::Relaxed);
		self.probe.dirty.store(false, Ordering::Relaxed);

		let probe = Arc::clone(&self.probe);
		let state = self.state.clone();
		let view = &mut self.view;

		let mut element = self.owner.with(|| {
			state.build(|| {
				probe.this.with_observer(|| {
					crate::reactive::defer_regions_scope(|| {
						let mut element = (view)();
						resolve_direct_reactive(&mut element);
						element
					})
				})
			})
		});

		let appearance = crate::appearance::chosen();
		element.props.appearance = appearance;
		self.sent_appearance = appearance;
		self.root_tracked = self.probe.tracked.load(Ordering::Relaxed);
		element
	}

	fn dispatch_layout_changes(&mut self) -> Result<(), ControlTreeError> {
		let changes = self.surface.take_layout_changes();

		if changes.is_empty() || self.layout_depth >= MAX_LAYOUT_FEEDBACK {
			return Ok(());
		}

		self.layout_depth += 1;
		let result = (|| {
			for (node, rect) in changes {
				self.dispatch(node, &NativeEvent::Layout(rect))?;
			}

			Ok(())
		})();
		self.layout_depth -= 1;
		result
	}
}

impl<B: NativeBackend> Drop for DirectHost<B> {
	fn drop(&mut self) {
		self.probe.clear();
		self.owner.cleanup();
	}
}

/// Expands deferred reactive regions (`For`, `Show`) and subscribes element
/// bindings (`Text(|| ...)`, `background_from`, …) inside the active observer.
fn resolve_direct_reactive(element: &mut Element) {
	if element.is_kept() {
		return;
	}

	if let Some(region) = element.take_region() {
		element.children = crate::reactive::defer_regions_scope(|| region.render())
			.into_iter()
			.map(|(key, mut child)| {
				child.apply_region_key(key);
				child
			})
			.collect();
	}

	if !element.bindings().is_empty() {
		let values = element.bindings().read_all();
		apply_bound_values(element, values);
	}

	for child in &mut element.children {
		resolve_direct_reactive(child);
	}
}

fn apply_bound_values(element: &mut Element, values: BoundValues) {
	if let Some(text) = values.text {
		element.props.text = Some(text);
	}

	if let Some(background) = values.background {
		element.props.background = Some(background);
	}

	if let Some(color) = values.color {
		element.props.color = Some(color);
	}

	if let Some(opacity) = values.opacity {
		element.props.rare.get_mut().opacity = Some(opacity);
	}

	if let Some(value) = values.value {
		element.props.rare.get_mut().value = Some(value);
	}

	if let Some(checked) = values.checked {
		element.props.rare.get_mut().checked = Some(checked);
	}

	if let Some(enabled) = values.enabled {
		element.props.enabled = Some(enabled);
	}

	if let Some(hidden) = values.hidden {
		element.props.aria_mut().hidden = Some(hidden);
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use super::DirectHost;
	use super::unchanged;
	use super::viewport;
	use crate::Element;
	use crate::EventOutcome;
	use crate::NativeEvent;
	use crate::NativeKind;
	use crate::components::Button;
	use crate::components::Text;
	use crate::components::View;
	use crate::reactive::For;
	use crate::reactive::Get;
	use crate::reactive::RwSignal;
	use crate::reactive::Set;
	use crate::reactive::Show;
	use crate::reactive::Update;
	use crate::remember::remember;

	#[test]
	fn the_pointer_restyles_without_building_the_tree_again() {
		let builds = Arc::new(AtomicUsize::new(0));
		let heard = Arc::new(AtomicUsize::new(0));
		let (building, hearing) = (Arc::clone(&builds), Arc::clone(&heard));
		let mut host = DirectHost::headless(move || {
			building.fetch_add(1, Ordering::Relaxed);
			let hearing = Arc::clone(&hearing);
			View()
				.child(Button("Quiet").class("opacity-50 hover:opacity-75 active:opacity-100"))
				.child(View().class("hover:opacity-75").on_hover(move |_| {
					hearing.fetch_add(1, Ordering::Relaxed);
				}))
		});
		host.start(390.0, 844.0).unwrap();
		let children = host.surface().children(host.root().unwrap()).to_vec();
		let mut opacity_after = |id, event| {
			host.dispatch(id, &event).unwrap();
			host.surface().props(id).opacity
		};
		let [quiet, loud] = children[..] else {
			panic!("two children");
		};
		let enter = NativeEvent::Hover { entered: true };
		let leave = NativeEvent::Hover { entered: false };
		assert_eq!(opacity_after(quiet, enter.clone()), Some(0.75));
		assert_eq!(opacity_after(quiet, NativeEvent::PressIn), Some(1.0));
		assert_eq!(opacity_after(quiet, NativeEvent::PressOut), Some(0.75));
		assert_eq!(opacity_after(quiet, leave), Some(0.5));
		assert_eq!(builds.load(Ordering::Relaxed), 1);

		assert_eq!(heard.load(Ordering::Relaxed), 0);
		assert_eq!(opacity_after(loud, enter), Some(0.75));
		assert_eq!(heard.load(Ordering::Relaxed), 1);
	}

	#[test]
	fn renders_reactively_on_press_and_flush() {
		let count = RwSignal::new(0_usize);
		let builds = Arc::new(AtomicUsize::new(0));
		let builds_in_view = Arc::clone(&builds);

		let mut host = DirectHost::headless(move || {
			builds_in_view.fetch_add(1, Ordering::Relaxed);
			View()
				.child(Text(format!("Count: {}", count.get())))
				.child(Button("Inc").on_press(move || count.update(|value| *value += 1)))
		});

		host.start(390.0, 844.0).unwrap();
		assert_eq!(builds.load(Ordering::Relaxed), 1);

		let root = host.root().unwrap();
		let children = host.surface().children(root).to_vec();
		assert_eq!(
			host.surface().props(children[0]).text.as_deref(),
			Some("Count: 0")
		);

		let outcome = host.dispatch(children[1], &NativeEvent::Press).unwrap();
		assert_eq!(outcome, EventOutcome::Handled);
		assert_eq!(builds.load(Ordering::Relaxed), 2);
		assert_eq!(
			host.surface().props(children[0]).text.as_deref(),
			Some("Count: 1")
		);

		// External signal update flushes cleanly and skips when clean.
		count.set(42);
		assert!(host.flush().unwrap());
		assert_eq!(
			host.surface().props(children[0]).text.as_deref(),
			Some("Count: 42")
		);
		assert!(!host.flush().unwrap());
	}

	#[test]
	fn remembers_screen_local_state_across_rebuilds() {
		let mut host = DirectHost::headless(|| {
			let clicks = remember(|| 0_usize);
			View()
				.child(Text(format!("Clicks: {}", clicks.get())))
				.child(Button("Tap").on_press(move || clicks.update(|value| *value += 1)))
		});

		host.start(390.0, 844.0).unwrap();
		let root = host.root().unwrap();
		let button = host.surface().children(root)[1];

		host.dispatch(button, &NativeEvent::Press).unwrap();
		host.dispatch(button, &NativeEvent::Press).unwrap();

		let label = host.surface().children(root)[0];
		assert_eq!(
			host.surface().props(label).text.as_deref(),
			Some("Clicks: 2")
		);
	}

	#[test]
	fn plain_view_unchanged_skips_rebuild_and_exposes_viewport() {
		let builds = Arc::new(AtomicUsize::new(0));
		let builds_in_view = Arc::clone(&builds);
		let seen_viewport = Arc::new(std::sync::Mutex::new(None));
		let viewport_in_view = Arc::clone(&seen_viewport);

		let mut host = DirectHost::headless(move || {
			builds_in_view.fetch_add(1, Ordering::Relaxed);
			*viewport_in_view.lock().unwrap() = viewport();
			View().child(Button("Noop").on_press(unchanged))
		});

		host.start(412.0, 915.0).unwrap();
		assert_eq!(builds.load(Ordering::Relaxed), 1);
		assert_eq!(*seen_viewport.lock().unwrap(), Some((412.0, 915.0)));

		let root = host.root().unwrap();
		let button = host.surface().children(root)[0];
		let outcome = host.dispatch(button, &NativeEvent::Press).unwrap();
		assert_eq!(outcome, EventOutcome::Handled);
		assert_eq!(
			builds.load(Ordering::Relaxed),
			1,
			"calling unchanged() skips rebuilding a plain view"
		);

		host.set_viewport(800.0, 600.0).unwrap();
		assert_eq!(builds.load(Ordering::Relaxed), 2);
		assert_eq!(*seen_viewport.lock().unwrap(), Some((800.0, 600.0)));
	}

	#[test]
	fn skips_unchanged_memo_rows_and_reconciles_new_ones() {
		let row_builds = Arc::new(AtomicUsize::new(0));
		let window = RwSignal::new(0_usize..3_usize);
		let row_builds_in_view = Arc::clone(&row_builds);

		let mut host = DirectHost::headless(move || {
			let range = window.get();
			View().children(range.map(|index| {
				let row_builds = Arc::clone(&row_builds_in_view);
				Element::memo(index, move || {
					row_builds.fetch_add(1, Ordering::Relaxed);
					View().key(index).child(Text(format!("Row {index}")))
				})
				.key(index)
			}))
		});

		host.start(390.0, 844.0).unwrap();
		assert_eq!(row_builds.load(Ordering::Relaxed), 3);

		// Slide the window by 1 row: rows 1 and 2 must be skipped completely.
		window.set(1..4);
		assert!(host.flush().unwrap());
		assert_eq!(
			row_builds.load(Ordering::Relaxed),
			4,
			"only the newly entered row should build"
		);

		let root = host.root().unwrap();
		let rows = host.surface().children(root);
		assert_eq!(rows.len(), 3);
		for (slot, expected) in (1..4).enumerate() {
			let text = host.surface().children(rows[slot])[0];
			assert_eq!(host.surface().kind(text), NativeKind::Text);
			assert_eq!(
				host.surface().props(text).text.as_deref(),
				Some(format!("Row {expected}").as_str())
			);
		}
	}

	#[test]
	fn bindings_for_and_show_update_on_flush() {
		let label = RwSignal::new("alpha".to_owned());
		let items = RwSignal::new(vec!["a", "b"]);
		let visible = RwSignal::new(false);

		let mut host = DirectHost::headless(move || {
			View()
				.child(Element::text_from(move || label.get()))
				.child(For(move || items.get(), |item| *item, Text))
				.child(Show(move || visible.get(), || Text("shown")))
		});

		host.start(390.0, 844.0).unwrap();
		let root = host.root().unwrap();
		let top = host.surface().children(root).to_vec();
		assert_eq!(host.surface().props(top[0]).text.as_deref(), Some("alpha"));
		assert_eq!(host.surface().children(top[1]).len(), 2);
		assert_eq!(host.surface().children(top[2]).len(), 0);

		label.set("beta".to_owned());
		items.set(vec!["a", "b", "c"]);
		visible.set(true);
		assert!(host.flush().unwrap());

		let top = host.surface().children(root).to_vec();
		assert_eq!(host.surface().props(top[0]).text.as_deref(), Some("beta"));
		assert_eq!(host.surface().children(top[1]).len(), 3);
		assert_eq!(host.surface().children(top[2]).len(), 1);
	}
}
