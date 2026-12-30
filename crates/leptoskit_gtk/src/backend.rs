//! GTK ownership, mutation application, and controlled native input.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt::Write;
use std::hash::BuildHasherDefault;
use std::hash::Hasher;
use std::rc::Rc;
use std::rc::Weak;
use std::sync::Arc;
use std::time::Duration;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use leptoskit_native::Aria;
use leptoskit_native::Capitalize;
use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::Keyboard;
use leptoskit_native::Live;
use leptoskit_native::Mutation;
use leptoskit_native::MutationList;
use leptoskit_native::NativeBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeProps;
use leptoskit_native::PointerDecision;
use leptoskit_native::PointerKind;
use leptoskit_native::PointerPhase;
use leptoskit_native::PointerRoute;
use leptoskit_native::PointerSample;
use leptoskit_native::Progress;
use leptoskit_native::Role;
use leptoskit_native::SharedTextMeasurer;
use leptoskit_native::TextAlign;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Rect;

use crate::frame::Frame;
use crate::measure::GtkTextMeasurer;
use crate::overlay::Overlay;
use crate::pointer;
use crate::pointer::Pointer;

/// Runs on the GTK thread, outside backend borrows. It may update the surface.
pub type EventListener = Rc<dyn Fn(NodeId, NativeEvent)>;

/// Runs on the GTK thread, outside backend borrows, and says whether the
/// application took the key. It may update the surface.
pub type KeyListener = Rc<dyn Fn(NodeId, &KeyPress) -> EventOutcome>;

struct Widget {
	kind: NativeKind,
	frame: Frame,
	control: gtk::Widget,
	/// The frame children go in: a view's own frame, or one inside the
	/// control. Only containers, pressables and scroll views show one, so
	/// the rest make it only if a child comes.
	content: OnceCell<Frame>,
	props: NativeProps,
	parent: Option<NodeId>,
	children: Vec<NodeId>,
	rect: graphene::Rect,
	/// Made when the widget first needs a stylesheet.
	css: OnceCell<gtk::CssProvider>,
	css_text: RefCell<String>,
	/// Whether `css` styles the control. Text and plain views go without
	/// until they need it: GTK keeps a style cascade for each widget with
	/// its own stylesheet, and dropping one searches every other cascade's
	/// signal handlers.
	styled: Cell<bool>,
	animation: Option<glib::SourceId>,
	radio_anchor: Option<gtk::CheckButton>,
	/// Set for a `Modal` or `Popover`: GTK shows its frame in a window of
	/// its own, so the frame is never a child of its parent's.
	overlay: Option<Overlay>,
	/// The ARIA the control was last given, to take back what an update
	/// drops.
	described: RefCell<Option<Box<Aria>>>,
	pointer: Pointer,
	/// Delivers what `pointer` hears.
	emit: pointer::Emit,
}

impl Widget {
	fn content(&self) -> &Frame {
		self.content.get_or_init(Frame::new)
	}

	fn css(&self) -> &gtk::CssProvider {
		self.css.get_or_init(gtk::CssProvider::new)
	}

	/// Matches the widget's tooltip and pointer controllers to its props.
	fn sync_pointer(&mut self) {
		self.pointer
			.sync(self.frame.upcast_ref(), &self.props, &self.emit);
	}
}

#[derive(Default)]
struct State {
	widgets: HashMap<NodeId, Widget, Ids>,
	listener: Option<EventListener>,
	key_listener: Option<KeyListener>,
	/// Whether an input method is putting a character together in a field.
	composing: Rc<Cell<bool>>,
	suppressed: Rc<Cell<bool>>,
	dark: Option<bool>,
	hosts: Vec<Host>,
	resize_listener: Option<Rc<dyn Fn(f32, f32)>>,
	pointer: Option<Rc<dyn Fn(PointerSample) -> PointerDecision>>,
	clock: Option<Rc<dyn Fn(u64) -> PointerDecision>>,
	gesture_timer: Option<glib::SourceId>,
	/// The overlays on screen, in the order they opened.
	overlays: Vec<NodeId>,
	/// Whether popovers wait to open on the main loop's next idle turn.
	opening: bool,
	/// The windows already listening for keys and for a press outside a
	/// popover.
	watched: Vec<glib::WeakRef<gtk::Window>>,
	/// The scroll views given a new offset, scrolled once the batch's
	/// layout says how far each one can go.
	scrolls: Vec<NodeId>,
	/// The widgets the next refresh configures: those created or given new
	/// props, and those mapped or unmapped, since GTK resets an accessible's
	/// hidden state when it maps. Shared with the map handlers, which run
	/// while the state may be borrowed.
	restyle: Rc<RefCell<HashSet<NodeId, Ids>>>,
	/// How many widgets are a `Modal` or `Popover`. Without any, a child's
	/// frame goes at its index, with no siblings to count.
	overlay_widgets: usize,
}

/// Hashes the node ids the backend keys its widgets by. Commits look widgets
/// up by id constantly, and `SipHash` was 3% of mounting 1,000 cards.
type Ids = BuildHasherDefault<IdHasher>;

/// A multiply-rotate hash, after rustc's `FxHash`. Node ids come from the
/// surface, so resistance to crafted collisions buys nothing.
#[derive(Default)]
struct IdHasher(u64);

impl IdHasher {
	const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

	fn add(&mut self, word: u64) {
		self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::SEED);
	}
}

impl Hasher for IdHasher {
	fn finish(&self) -> u64 {
		self.0
	}

	fn write(&mut self, bytes: &[u8]) {
		for byte in bytes {
			self.add(u64::from(*byte));
		}
	}

	fn write_usize(&mut self, word: usize) {
		self.add(word as u64);
	}
}

struct Host {
	frame: glib::WeakRef<Frame>,
	root: Option<NodeId>,
}

/// Drops named controls out of the tree and puts them back.
///
/// GTK 4.22 can mark their accessible context realized before the bus is
/// connected. Reinserting them after the window is mapped publishes a live
/// object. The explicit name is applied after `GtkButton`'s labelled-by
/// relation. The slider already registers, and reparenting it would reset
/// its value.
fn reregister_accessible_controls(state: &RefCell<State>) {
	let controls = state
		.borrow()
		.widgets
		.values()
		.filter(|widget| {
			matches!(
				widget.kind,
				NativeKind::Button
					| NativeKind::Pressable
					| NativeKind::Checkbox
					| NativeKind::Radio
					| NativeKind::Vector
					| NativeKind::Switch
			)
		})
		.map(|widget| {
			(
				widget.control.clone(),
				widget.props.accessibility_label.clone(),
			)
		})
		.collect::<Vec<_>>();

	for (control, label) in &controls {
		let parent = control.parent();
		let next = control.next_sibling();

		if let Some(parent) = parent.as_ref() {
			control.unparent();
			control.insert_before(parent, next.as_ref());
		}

		if let Some(label) = label.as_deref() {
			control.reset_relation(gtk::AccessibleRelation::LabelledBy);
			control.update_property(&[gtk::accessible::Property::Label(label)]);
		}
	}
}

/// Names the program after its file, as `GtkApplication` does. A host that only
/// calls [`gtk::init`] leaves it without a name, and assistive technology then
/// lists the app as "Unnamed".
fn name_program() {
	if glib::prgname().is_some() {
		return;
	}

	let path = std::env::args_os().next().map(std::path::PathBuf::from);
	let name = path.as_deref().and_then(std::path::Path::file_name);
	glib::set_prgname(name.and_then(std::ffi::OsStr::to_str));
}

/// Real GTK4 widgets, created and mutated on the initializing GTK thread.
///
/// Call [`gtk::init`] on the application thread before constructing this
/// backend. The native controls retain their identity during property and
/// layout updates.
pub struct GtkBackend {
	state: Rc<RefCell<State>>,
	/// Whether a batch is being applied. Its mutations leave reconfiguring
	/// the tree and the scroll extents to the end of the batch, so a batch
	/// costs the tree once rather than once per mutation.
	applying: bool,
	/// The nodes the batch being applied deletes.
	doomed: HashSet<NodeId, Ids>,
	/// Deleted nodes whose frames stay in their deleted parents' until GTK
	/// drops the subtree they are in.
	left_in_parent: HashSet<NodeId, Ids>,
	pool: Pool,
	/// Leaves out the views that only arrange their children.
	flattener: leptoskit_native::flatten::Flattener,
}

/// At most this many text frames, and as many view frames, wait for new
/// nodes.
const POOL_LIMIT: usize = 4096;

/// Text and view frames from deleted nodes, kept for new ones.
///
/// GTK spends about 50,000 instructions making a widget and dropping it
/// again, and a list that replaces its rows, or scrolls through them, does
/// both all the time. A frame comes here only when nothing it was given
/// outlasts the props its next node sets: no explicit accessible role or
/// other accessibility property, no stylesheet of its own, and no children.
#[derive(Default)]
struct Pool {
	texts: Vec<crate::text::Text>,
	views: Vec<Frame>,
	/// The frames of the nodes the batch being applied deletes. A subtree
	/// comes down children first, and a child's frame may stay in its
	/// deleted parent's until the batch is in, when the whole subtree is off
	/// the screen and taking frames apart costs GTK little.
	pending: Vec<(NativeKind, Frame)>,
}

impl Pool {
	/// A frame for a new node of `kind`, from the pool when one is there.
	fn frame(&mut self, kind: NativeKind, props: &NativeProps) -> Frame {
		match kind {
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => self
				.texts
				.pop()
				.map_or_else(|| crate::text::Text::new().upcast(), Cast::upcast),
			// GTK takes an accessible role only before it first shows the
			// widget, so a view with one gets a new frame.
			NativeKind::View if props.aria().role.is_none() => self.views.pop().unwrap_or_default(),
			_ => Frame::new(),
		}
	}

	/// Whether `widget`'s frame can serve another node once it is deleted.
	fn takes(widget: &Widget) -> bool {
		let plain = match widget.kind {
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => {
				widget.content.get().is_none()
			}
			NativeKind::View => widget.children.is_empty(),
			_ => false,
		};

		plain
			&& widget.overlay.is_none()
			&& !widget.styled.get()
			&& widget.props.aria().is_empty()
			&& !pointer::tracks(&widget.props)
	}

	/// Takes the batch's deleted frames out of the frames that still hold
	/// them and keeps them for new nodes.
	fn settle(&mut self) {
		// Children first, as they were deleted, so a parent is empty by the
		// time its turn comes.
		for (kind, frame) in std::mem::take(&mut self.pending) {
			if let Some(parent) = frame.parent() {
				match parent.downcast::<Frame>() {
					Ok(parent) => parent.remove(&frame),
					Err(_) => frame.unparent(),
				}
			}

			// A frame still holding a child it could not give back goes.
			if frame.first_child().is_some() {
				continue;
			}

			match kind {
				NativeKind::Text | NativeKind::TextRun | NativeKind::RichText
					if self.texts.len() < POOL_LIMIT =>
				{
					if let Ok(text) = frame.downcast::<crate::text::Text>() {
						self.texts.push(text);
					}
				}

				NativeKind::View if self.views.len() < POOL_LIMIT => self.views.push(frame),
				_ => {}
			}
		}
	}
}

impl std::fmt::Debug for GtkBackend {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("GtkBackend")
			.field("widgets", &self.state.borrow().widgets.len())
			.finish_non_exhaustive()
	}
}

impl Default for GtkBackend {
	fn default() -> Self {
		Self::new()
	}
}

impl GtkBackend {
	/// Creates a backend after GTK initialization on the current thread.
	///
	/// # Panics
	/// Panics if GTK was not initialized on this thread.
	pub fn new() -> Self {
		assert!(
			gtk::is_initialized_main_thread(),
			"initialize GTK on the application thread first"
		);
		name_program();
		Self {
			state: Rc::new(RefCell::new(State::default())),
			applying: false,
			doomed: HashSet::default(),
			left_in_parent: HashSet::default(),
			pool: Pool::default(),
			flattener: leptoskit_native::flatten::Flattener::presenting_overlays(),
		}
	}

	/// Replaces the platform event callback.
	pub fn set_event_listener(&self, listener: impl Fn(NodeId, NativeEvent) + 'static) {
		self.state.borrow_mut().listener = Some(Rc::new(listener));
	}

	/// Removes the event callback without changing the widget hierarchy.
	pub fn clear_event_listener(&self) {
		self.state.borrow_mut().listener = None;
	}

	/// Receives each key pressed in a window of this backend, at the element
	/// with focus or at the root, before a control acts on it. The control
	/// never sees a key the listener answers [`EventOutcome::Handled`] for.
	///
	/// Deliver it to the surface as a [`NativeEvent::Key`], which runs the
	/// `on_key` handlers around the element and then the app's shortcuts.
	pub fn set_key_listener(&self, listener: impl Fn(NodeId, &KeyPress) -> EventOutcome + 'static) {
		self.state.borrow_mut().key_listener = Some(Rc::new(listener));
	}

	/// Receives pointer samples in the window's layout coordinates.
	///
	/// The window's capture controller and
	/// [`deliver_pointer`](Self::deliver_pointer) both call this. A claimed
	/// gesture stops the event; anything else is also delivered to the
	/// widget under the pointer.
	pub fn set_pointer_listener(
		&self,
		listener: impl Fn(PointerSample) -> PointerDecision + 'static,
	) {
		self.state.borrow_mut().pointer = Some(Rc::new(listener));
	}

	/// Advances gestures waiting on the clock. `now_ms` matches the sample
	/// clock.
	pub fn set_gesture_clock(&self, clock: impl Fn(u64) -> PointerDecision + 'static) {
		self.state.borrow_mut().clock = Some(Rc::new(clock));
	}

	/// Feeds one pointer sample through the same listener the window controller
	/// uses.
	pub fn deliver_pointer(&self, sample: PointerSample) -> PointerDecision {
		let listener = self.state.borrow().pointer.clone();
		let Some(listener) = listener else {
			return PointerDecision::platform();
		};
		let decision = listener(sample);
		self.arm_gesture(decision, sample.time_ms);
		decision
	}

	/// Receives window content sizes in GTK logical pixels after allocation.
	/// The callback runs from the `GLib` event loop, outside layout and backend
	/// borrows, so it can update the surface's viewport and reconcile safely.
	pub fn set_resize_listener(&self, listener: impl Fn(f32, f32) + 'static) {
		self.state.borrow_mut().resize_listener = Some(Rc::new(listener));
	}

	/// The zero-minimum outer widget whose bounds are the committed Yoga frame.
	pub fn view(&self, id: NodeId) -> Option<gtk::Widget> {
		self.state
			.borrow()
			.widgets
			.get(&id)
			.map(|widget| widget.frame.clone().upcast())
	}

	/// The native control, for host accessibility integration and native
	/// testing.
	pub fn control(&self, id: NodeId) -> Option<gtk::Widget> {
		self.state
			.borrow()
			.widgets
			.get(&id)
			.map(|widget| widget.control.clone())
	}

	/// Whether a `Modal`'s window or a `Popover`'s popover is on screen.
	/// `None` for any other node.
	pub fn overlay_shown(&self, id: NodeId) -> Option<bool> {
		self.state
			.borrow()
			.widgets
			.get(&id)?
			.overlay
			.as_ref()
			.map(Overlay::is_shown)
	}

	/// The window a `Modal` shows in, for native testing.
	pub fn overlay_window(&self, id: NodeId) -> Option<gtk::Window> {
		self.state
			.borrow()
			.widgets
			.get(&id)?
			.overlay
			.as_ref()?
			.window()
	}

	/// The popover a `Popover` shows in, for native testing.
	pub fn overlay_popover(&self, id: NodeId) -> Option<gtk::Popover> {
		self.state
			.borrow()
			.widgets
			.get(&id)?
			.overlay
			.as_ref()?
			.popover()
	}

	/// Shows the committed root in a desktop window. The host owns its
	/// lifetime.
	///
	/// A `Modal` or `Popover` that is already open shows now that there is
	/// a window for it.
	pub fn open_window(
		&self,
		root: NodeId,
		title: &str,
		width: i32,
		height: i32,
	) -> Option<gtk::Window> {
		let view = self.view(root)?;

		if view.parent().is_some() {
			return None;
		}

		Some(self.window(Some(root), title, width, height))
	}

	/// Shows a host before a guest has committed its first root.
	/// The first unmounted root committed later attaches to the existing host;
	/// clearing and replacing that root preserves the same native window.
	pub fn create_window(&self, title: &str, width: i32, height: i32) -> gtk::Window {
		let root = self.state.borrow().widgets.iter().find_map(|(id, widget)| {
			(widget.parent.is_none() && widget.frame.parent().is_none()).then_some(*id)
		});
		self.window(root, title, width, height)
	}

	fn window(&self, root: Option<NodeId>, title: &str, width: i32, height: i32) -> gtk::Window {
		let guard = Suppression::new(&self.state);
		let host = Frame::new();
		if let Some(widget) = root.and_then(|root| {
			self.state
				.borrow()
				.widgets
				.get(&root)
				.map(|widget| (widget.frame.clone(), widget.rect))
		}) {
			host.put(&widget.0, widget.1, 0, false);
		}

		self.state.borrow_mut().hosts.push(Host {
			frame: host.downgrade(),
			root,
		});
		let weak = Rc::downgrade(&self.state);
		host.set_resize_listener(move |width, height| {
			let listener = weak
				.upgrade()
				.and_then(|state| state.borrow().resize_listener.clone());
			if let Some(listener) = listener {
				listener(width as f32, height as f32);
			}
		});
		let window = gtk::Window::builder()
			.title(title)
			.default_width(width)
			.default_height(height)
			.child(&host)
			.build();

		self.track_pointers(&host);
		watch(&self.state, &window);
		// Present while notifications are suppressed. The first focus would
		// otherwise be reported as a mount event while the caller still
		// holds its surface borrow. Refresh after the window is mapped so a
		// spinner sees that and starts without emitting the focus event.
		window.present();
		restyle_all(&self.state.borrow());
		self.refresh();
		drop(guard);
		// GTK 4.22 marks an accessible context realized when it first assigns
		// a bus path, even if the AT-SPI connection is not up yet, and then
		// never registers that object. After the window maps, drop each named
		// control out of the tree and put it back so the next accessibility
		// walk registers a live object. An idle does that after this function
		// returns, so the caller's borrow is gone before the reparent runs.
		// Earlier GTK releases register the original context.
		if gtk::minor_version() >= 22 {
			let state = Rc::clone(&self.state);
			let once = Rc::new(Cell::new(false));

			let schedule = move || {
				if once.replace(true) {
					return;
				}

				let state = Rc::clone(&state);
				glib::idle_add_local_once(move || {
					reregister_accessible_controls(state.as_ref());
				});
			};

			if window.is_mapped() {
				schedule();
			} else {
				window.connect_map(move |_| schedule());
			}
		}

		window
	}

	fn track_pointers(&self, host: &Frame) {
		let controller = gtk::EventControllerLegacy::new();
		controller.set_propagation_phase(gtk::PropagationPhase::Capture);
		let state = Rc::downgrade(&self.state);
		let backend = Rc::downgrade(&self.state);
		controller.connect_event(move |_, event| {
			let Some(state) = state.upgrade() else {
				return glib::Propagation::Proceed;
			};
			let Some(sample) = pointer_sample(event) else {
				return glib::Propagation::Proceed;
			};
			let listener = state.borrow().pointer.clone();
			let Some(listener) = listener else {
				return glib::Propagation::Proceed;
			};
			let decision = listener(sample);
			if let Some(state) = backend.upgrade() {
				arm_timer(&state, decision, sample.time_ms);
			}
			if decision.route == PointerRoute::Claim {
				glib::Propagation::Stop
			} else {
				glib::Propagation::Proceed
			}
		});
		host.add_controller(controller);
	}

	fn arm_gesture(&self, decision: PointerDecision, now: u64) {
		arm_timer(&self.state, decision, now);
	}

	/// Renders a mapped root to a PNG using its actual GTK renderer.
	///
	/// # Errors
	/// Returns a GTK error if no render node or native renderer is available.
	pub fn snapshot_png(&self, root: NodeId) -> Result<Vec<u8>, glib::Error> {
		let widget = self
			.view(root)
			.ok_or_else(|| glib::Error::new(gtk::gio::IOErrorEnum::NotFound, "unknown root"))?;
		let paintable = gtk::WidgetPaintable::new(Some(&widget));
		let snapshot = gtk::Snapshot::new();
		paintable.snapshot(
			&snapshot,
			f64::from(widget.width()),
			f64::from(widget.height()),
		);
		let node = snapshot.to_node().ok_or_else(|| {
			glib::Error::new(
				gtk::gio::IOErrorEnum::Failed,
				"root must be mapped before snapshotting",
			)
		})?;
		let renderer = widget
			.native()
			.and_then(|native| native.renderer())
			.ok_or_else(|| {
				glib::Error::new(gtk::gio::IOErrorEnum::Failed, "root has no renderer")
			})?;
		let viewport = graphene::Rect::new(0.0, 0.0, widget.width() as f32, widget.height() as f32);
		Ok(renderer
			.render_texture(&node, Some(&viewport))
			.save_to_png_bytes()
			.to_vec())
	}

	fn refresh(&self) {
		Self::refresh_state(&self.state);
		refresh_overlays(&self.state, false);
	}

	/// Refreshes after a mutation applied on its own; a batch refreshes once
	/// at its end.
	fn refresh_if_unbatched(&self) {
		if !self.applying {
			self.refresh();
		}
	}

	fn update_scroll_extents_if_unbatched(&self, state: &State) {
		if !self.applying {
			update_scroll_extents(state);
		}
	}

	fn refresh_state(shared: &Rc<RefCell<State>>) {
		let guard = Suppression::new(shared);
		let mut state = shared.borrow_mut();
		let mut groups = HashMap::new();

		// GTK4.8's set_group(Some(..)) does not first unlink an existing
		// group. Reconstruct from detached members to avoid linked-list
		// cycles during repeated property commits or group reassignment.
		for widget in state
			.widgets
			.values()
			.filter(|widget| widget.kind == NativeKind::Radio)
		{
			widget
				.control
				.clone()
				.downcast::<gtk::CheckButton>()
				.expect("radio control")
				.set_group(None::<&gtk::CheckButton>);
		}

		for widget in state.widgets.values() {
			if let Some(anchor) = &widget.radio_anchor {
				anchor.set_group(None::<&gtk::CheckButton>);
			}
		}

		for (id, widget) in state
			.widgets
			.iter()
			.filter(|(_, widget)| widget.kind == NativeKind::Radio)
		{
			if let Some(group) = widget.props.radio_group.as_ref() {
				let mut root = *id;

				while let Some(parent) = state.widgets.get(&root).and_then(|widget| widget.parent) {
					root = parent;
				}

				let anchor = groups
					.entry((root, group.name()))
					.or_insert_with(|| widget.radio_anchor.clone().expect("radio anchor"));
				widget
					.control
					.clone()
					.downcast::<gtk::CheckButton>()
					.expect("radio control")
					.set_group(Some(anchor));
			}
		}

		for (root, name) in groups.keys() {
			let mut members = Vec::new();
			collect_visible_group(&state, *root, name, &mut members);

			for (index, id) in members.iter().enumerate() {
				state.widgets[id].control.update_relation(&[
					gtk::accessible::Relation::PosInSet(index as i32 + 1),
					gtk::accessible::Relation::SetSize(members.len() as i32),
				]);
				// GTK keeps set-position relations to itself, so the place in
				// the group goes into the description, unless the app has
				// described the option in its own words.
				if state.widgets[id].props.aria().description.is_none() {
					state.widgets[id].control.update_property(&[
						gtk::accessible::Property::Description(&format!(
							"Option {} of {}",
							index + 1,
							members.len()
						)),
					]);
				}
			}
		}

		// The controls a person changes, which a rejected change or the radio
		// regrouping above leaves out of step with their props.
		for widget in state
			.widgets
			.values()
			.filter(|widget| holds_user_state(widget.kind))
		{
			configure(widget, state.dark);
		}

		// Then what changed. Configuring shows and hides widgets, and the
		// ones that map or unmap with them come back round, so the loop ends
		// within the tree's depth.
		loop {
			let restyle = std::mem::take(&mut *state.restyle.borrow_mut());

			if restyle.is_empty() {
				break;
			}

			for widget in restyle.iter().filter_map(|id| state.widgets.get(id)) {
				configure(widget, state.dark);
			}
		}

		let active = state
			.widgets
			.iter()
			.filter(|(_, widget)| {
				matches!(
					widget.kind,
					NativeKind::ActivityIndicator | NativeKind::LinearProgressIndicator
				)
			})
			.map(|(id, widget)| {
				let visible = interactive(&state, *id);
				let running = match widget.kind {
					NativeKind::ActivityIndicator => widget.props.running.unwrap_or(true),
					NativeKind::LinearProgressIndicator => {
						widget.props.progress.unwrap_or_default() == Progress::Indeterminate
					}
					_ => false,
				};

				(*id, visible && running && widget.frame.is_mapped())
			})
			.collect::<Vec<_>>();

		for (id, animate) in active {
			let widget = state.widgets.get_mut(&id).expect("collected live widget");

			if let Ok(spinner) = widget.control.clone().downcast::<gtk::Spinner>() {
				spinner.set_spinning(animate);
			}

			if !animate {
				if let Some(source) = widget.animation.take() {
					source.remove();
				}

				continue;
			}

			if widget.kind != NativeKind::LinearProgressIndicator || widget.animation.is_some() {
				continue;
			}

			let weak = widget.control.downgrade();
			widget.animation = Some(glib::timeout_add_local(
				Duration::from_millis(80),
				move || {
					let Some(control) = weak.upgrade().and_downcast::<gtk::ProgressBar>() else {
						return glib::ControlFlow::Break;
					};
					control.pulse();
					glib::ControlFlow::Continue
				},
			));
		}

		drop(state);
		drop(guard);
	}
}

impl Drop for GtkBackend {
	fn drop(&mut self) {
		let guard = Suppression::new(&self.state);
		let mut state = self.state.borrow_mut();
		state.listener = None;
		state.resize_listener = None;

		for widget in state.widgets.values_mut() {
			stop(widget);

			if let Some(overlay) = widget.overlay.take() {
				overlay.close();
			}
		}

		// Hosts may still retain a root. Disconnect callbacks by clearing the
		// weakly referenced ownership map and stop all animations immediately.
		state.widgets.clear();
		drop(state);
		drop(guard);
	}
}

struct Suppression {
	flag: Rc<Cell<bool>>,
	previous: bool,
}

impl Suppression {
	fn new(state: &Rc<RefCell<State>>) -> Self {
		let flag = state.borrow().suppressed.clone();
		let previous = flag.replace(true);
		Self { flag, previous }
	}
}

impl Drop for Suppression {
	fn drop(&mut self) {
		self.flag.set(self.previous);
	}
}

impl GtkBackend {
	/// Reports where each scroll view an applied offset moved ended up.
	///
	/// Moving the adjustment raises its `value-changed` signal inside the
	/// commit, where every event is suppressed, so the report waits for the
	/// main loop's next idle turn, as the person's own scroll would. The
	/// `Scroll` event then says where the view is, as on the other
	/// platforms, and a virtual list follows it.
	fn report_scrolls(&self, scrolled: Vec<NodeId>) {
		if scrolled.is_empty() {
			return;
		}

		let weak = Rc::downgrade(&self.state);
		glib::idle_add_local_once(move || {
			let Some(state) = weak.upgrade() else {
				return;
			};
			let flag = state.borrow().suppressed.clone();

			for id in scrolled {
				let scroll = state.borrow().widgets.get(&id).and_then(|widget| {
					widget
						.control
						.downcast_ref::<gtk::ScrolledWindow>()
						.cloned()
				});

				if let Some(scroll) = scroll {
					let event = NativeEvent::Scroll {
						offset_x: scroll.hadjustment().value() as f32,
						offset_y: scroll.vadjustment().value() as f32,
					};
					emit(&weak, &flag, id, event);
				}
			}
		});
	}

	/// Moves keyboard focus to the widget a batch asked to focus.
	///
	/// The move waits for the main loop's next idle turn. By then the commit
	/// that asked for it has finished, so the `Focus` and `Blur` events it
	/// raises reach the application the way the person's own would.
	fn focus_requested(&self, target: Option<NodeId>) {
		let Some(id) = target else {
			return;
		};
		let state = Rc::downgrade(&self.state);
		glib::idle_add_local_once(move || {
			let widget = state.upgrade().and_then(|state| {
				let state = state.borrow();
				let widget = state.widgets.get(&id)?;
				let words = widget.props.spoken_text().map(ToOwned::to_owned);

				Some((widget.control.clone(), words))
			});
			let Some((control, words)) = widget else {
				return;
			};

			// GTK gives a text no focus, so a screen reader says it instead.
			if !holds_focus(&control)
				&& !control.grab_focus()
				&& let Some(words) = words
			{
				crate::accessibility::say(&control, &words, Live::Polite);
			}
		});
	}
}

/// Whether focus is on a control or inside it. Moving it there again is not
/// harmless: a text field that takes focus selects its text, so the next
/// letter typed would replace it.
fn holds_focus(control: &gtk::Widget) -> bool {
	control
		.root()
		.and_then(|root| root.focus())
		.is_some_and(|focus| focus == *control || focus.is_ancestor(control))
}

/// A text view grows with its text; the scrolled window keeps it inside the
/// frame Yoga gives the field. Its first line keeps clear of the frame's top
/// edge, as a `UITextView` insets its text.
fn text_area() -> gtk::ScrolledWindow {
	let view = gtk::TextView::builder()
		.wrap_mode(gtk::WrapMode::WordChar)
		.accepts_tab(false)
		.build();
	let scroll = gtk::ScrolledWindow::new();
	scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
	scroll.set_child(Some(&view));
	scroll
}

impl NativeBackend for GtkBackend {
	fn rive_visible(&self, id: NodeId) -> bool {
		let state = self.state.borrow();
		let Some(widget) = state.widgets.get(&id) else {
			return false;
		};
		let control = &widget.control;

		if !control.is_mapped() || !control.is_visible() || control.opacity() == 0.0 {
			return false;
		}

		let Some(root) = control.root() else {
			return false;
		};
		let Some(mut visible) = control.compute_bounds(&root) else {
			return false;
		};
		let mut ancestor = control.parent();

		while let Some(parent) = ancestor {
			if !parent.is_visible() || parent.opacity() == 0.0 {
				return false;
			}

			if parent.overflow() == gtk::Overflow::Hidden
				|| parent.is::<gtk::ScrolledWindow>()
				|| parent.is::<gtk::Viewport>()
			{
				let Some(bounds) = parent.compute_bounds(&root) else {
					return false;
				};
				let Some(clipped) = visible.intersection(&bounds) else {
					return false;
				};
				visible = clipped;
			}
			ancestor = parent.parent();
		}

		visible.width() > 0.0
			&& visible.height() > 0.0
			&& visible.x() < root.width() as f32
			&& visible.y() < root.height() as f32
			&& visible.x() + visible.width() > 0.0
			&& visible.y() + visible.height() > 0.0
	}

	fn present_rive(&mut self, id: NodeId, frame: &leptoskit_native::RiveFrame<'_>) -> bool {
		let state = self.state.borrow();
		let Some(widget) = state.widgets.get(&id) else {
			return false;
		};
		let Some(picture) = widget.control.downcast_ref::<gtk::Picture>() else {
			return false;
		};
		// GDK's immutable texture owns this one upload copy. No encoding or
		// guest/JSON transport is involved, and replacing it releases the old
		// one.
		let bytes = glib::Bytes::from_owned(frame.bytes().to_vec());
		let texture = gdk::MemoryTexture::new(
			frame.width() as i32,
			frame.height() as i32,
			gdk::MemoryFormat::R8g8b8a8Premultiplied,
			&bytes,
			frame.stride(),
		);
		picture.set_paintable(Some(&texture));

		true
	}

	fn apply(&mut self, mutations: &MutationList) {
		self.apply_owned(mutations.clone());
	}

	fn apply_owned(&mut self, mutations: MutationList) {
		let focus = mutations.focus_target();
		let mutations = self.flattener.translate(mutations.into_mutations());
		let guard = Suppression::new(&self.state);
		self.applying = true;
		crate::measure::forget_old_layouts();
		self.doomed.extend(mutations.iter().filter_map(|mutation| {
			if let Mutation::Delete { id } = mutation {
				Some(*id)
			} else {
				None
			}
		}));

		for mutation in &mutations {
			self.apply_one(mutation);
		}

		self.applying = false;
		self.doomed.clear();
		self.left_in_parent.clear();
		self.pool.settle();
		update_scroll_extents(&self.state.borrow());
		let scrolled = scroll_to_offsets(&mut self.state.borrow_mut());
		sync_hosts(&mut self.state.borrow_mut());
		self.refresh();

		drop(guard);
		self.report_scrolls(scrolled);
		self.focus_requested(focus);
	}

	fn create(&mut self, id: NodeId, kind: NativeKind, props: &NativeProps) {
		let frame = self.pool.frame(kind, props);
		let content = OnceCell::new();

		let control: gtk::Widget = match kind {
			NativeKind::View => content.get_or_init(|| frame.clone()).clone().upcast(),
			// A 3D scene draws in the generated hosts' Swift and Kotlin renderers (not
			// GTK yet), and a canvist editor has no native host yet; this backend
			// holds their place as an empty view.
			NativeKind::Modal
			| NativeKind::Popover
			| NativeKind::Form
			| NativeKind::HiddenInput
			| NativeKind::FileInput
			| NativeKind::Custom(_)
			| NativeKind::Scene3d
			| NativeKind::Canvas
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
			| NativeKind::CanvistEditor => content.get_or_init(Frame::new).clone().upcast(),
			NativeKind::Text | NativeKind::TextRun | NativeKind::RichText => frame.clone().upcast(),
			NativeKind::Button => gtk::Button::new().upcast(),
			NativeKind::Pressable => {
				let button = gtk::Button::new();
				let content = content.get_or_init(Frame::decorative);
				content.set_can_target(false);
				button.set_child(Some(content));
				button.upcast()
			}
			NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput => {
				let entry = crate::field::Field::new();
				entry.set_visibility(kind != NativeKind::PasswordInput);
				entry.set_input_purpose(match kind {
					NativeKind::PasswordInput => gtk::InputPurpose::Password,
					NativeKind::NumberInput => gtk::InputPurpose::Number,
					_ => gtk::InputPurpose::FreeForm,
				});

				entry.upcast()
			}
			NativeKind::TextArea => text_area().upcast(),
			NativeKind::Switch => gtk::Switch::new().upcast(),
			NativeKind::Checkbox => gtk::CheckButton::new().upcast(),
			NativeKind::Radio => crate::radio::Radio::new().upcast(),
			NativeKind::Select => crate::select::new().upcast(),
			NativeKind::ColorPicker => gtk::ColorButton::new().upcast(),
			NativeKind::Slider => {
				let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
				scale.set_draw_value(false);
				scale.upcast()
			}
			NativeKind::LinearProgressIndicator => gtk::ProgressBar::new().upcast(),
			NativeKind::ActivityIndicator => gtk::Spinner::new().upcast(),
			NativeKind::Image | NativeKind::Rive => {
				let picture = gtk::Picture::new();
				picture.set_can_shrink(true);
				picture.upcast()
			}
			NativeKind::ScrollView => scroll_view(content.get_or_init(Frame::new)),
			NativeKind::Vector => crate::vector::Vector::new(crate::vector::role(props)).upcast(),
		};

		let css = OnceCell::new();
		let radio_anchor = (kind == NativeKind::Radio).then(|| radio_anchor(&control));

		let styled = needs_stylesheet(kind, props);

		if styled {
			control.style_context().add_provider(
				css.get_or_init(gtk::CssProvider::new),
				gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
			);
		}

		// A provider styles only the widget it is added to, and a text
		// area's text lives in the view inside its scrolled window.
		if kind == NativeKind::TextArea
			&& let Some(view) = control
				.downcast_ref::<gtk::ScrolledWindow>()
				.and_then(gtk::ScrolledWindow::child)
		{
			view.style_context().add_provider(
				css.get_or_init(gtk::CssProvider::new),
				gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
			);
		}

		// The theme draws a picker as the button inside it.
		if let Some(button) = picker_button(kind, &control) {
			button.style_context().add_provider(
				css.get_or_init(gtk::CssProvider::new),
				gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
			);
		}

		// GTK fixes the accessible role of native controls itself; an
		// explicit role restyles plain containers at creation. A spinner has
		// none of its own, and GTK keeps the name of such a widget to itself.
		// A dialog's role goes on its window.
		if kind != NativeKind::Modal
			&& let Some(role) = crate::accessibility::created_role(kind, props)
		{
			control.set_accessible_role(role);
		}

		if kind == NativeKind::Switch {
			let mut child = control.first_child();

			while let Some(widget) = child {
				if widget.css_name() == "slider" {
					widget.style_context().add_provider(
						css.get_or_init(gtk::CssProvider::new),
						gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
					);
				}

				child = widget.next_sibling();
			}
		}

		// A view's or a text's frame is its control too.
		if !matches!(
			kind,
			NativeKind::View | NativeKind::Text | NativeKind::TextRun | NativeKind::RichText
		) {
			frame.put(&control, graphene::Rect::new(0.0, 0.0, 0.0, 0.0), 0, true);
		}

		let emit = emitter(&self.state, id);
		let mut widget = Widget {
			kind,
			frame,
			control,
			content,
			props: props.clone(),
			parent: None,
			children: Vec::new(),
			rect: graphene::Rect::new(0.0, 0.0, 0.0, 0.0),
			css,
			css_text: RefCell::new(String::new()),
			styled: Cell::new(styled),
			animation: None,
			radio_anchor,
			overlay: None,
			described: RefCell::default(),
			pointer: Pointer::default(),
			emit: Rc::clone(&emit),
		};
		widget.sync_pointer();
		widget.overlay = matches!(kind, NativeKind::Modal | NativeKind::Popover).then(|| {
			let dialog = (kind == NativeKind::Modal)
				.then(|| crate::accessibility::role(props.aria().role.unwrap_or(Role::Dialog)));
			Overlay::new(dialog, &widget.frame, move || emit(NativeEvent::Dismiss))
		});
		connect(&self.state, id, &widget);
		crate::accessibility::announce(&widget.control, None, props, kind);
		let mut state = self.state.borrow_mut();

		if kind == NativeKind::ScrollView && props.scroll_offset.is_some() {
			state.scrolls.push(id);
		}

		state.restyle.borrow_mut().insert(id);
		state.overlay_widgets += usize::from(widget.overlay.is_some());
		state.widgets.insert(id, widget);
		drop(state);
		self.refresh_if_unbatched();
	}

	fn update_props(&mut self, id: NodeId, props: &NativeProps) {
		let mut state = self.state.borrow_mut();
		let mut scrolls = false;

		if let Some(widget) = state.widgets.get_mut(&id) {
			// A scroll view scrolls when its offset changes, and not again
			// while it holds the same one.
			scrolls = widget.kind == NativeKind::ScrollView
				&& props.scroll_offset.is_some()
				&& props.scroll_offset != widget.props.scroll_offset;
			crate::accessibility::announce(
				&widget.control,
				Some(&widget.props),
				props,
				widget.kind,
			);
			let emptied = props.field_text().is_none() && widget.props.field_text().is_some();
			widget.props = props.clone();
			widget.sync_pointer();

			if widget.kind == NativeKind::Vector {
				update_vector_role(widget);
			}

			// The refresh writes only a text the app gives, so a field that
			// loses its own is emptied here.
			if emptied {
				if let Some(entry) = widget.control.downcast_ref::<gtk::Entry>() {
					entry.set_text("");
				} else if let Some(view) = text_view(widget) {
					view.buffer().set_text("");
				}
			}

			state.restyle.borrow_mut().insert(id);
		}

		if scrolls {
			state.scrolls.push(id);
		}

		drop(state);
		self.refresh_if_unbatched();

		if !self.applying {
			let scrolled = {
				let state = &mut *self.state.borrow_mut();
				update_scroll_extents(state);
				scroll_to_offsets(state)
			};
			self.report_scrolls(scrolled);
		}
	}

	fn update_layout(&mut self, id: NodeId, x: f32, y: f32, width: f32, height: f32) {
		let mut state = self.state.borrow_mut();
		let Some(widget) = state.widgets.get_mut(&id) else {
			return;
		};
		widget.rect = graphene::Rect::new(x, y, width, height);

		// An overlay's frame is in viewport coordinates, and its own window
		// is placed once the batch is in.
		if widget.overlay.is_some() {
			drop(state);
			self.refresh_if_unbatched();

			return;
		}

		let parent = widget.parent;
		let frame = widget.frame.clone();
		let rect = widget.rect;

		if let Some(parent) = parent.and_then(|parent| state.widgets.get(&parent)) {
			parent.content().position(&frame, rect);
		} else if let Some(host) = frame.parent().and_downcast::<Frame>() {
			host.position(&frame, rect);
		}

		self.update_scroll_extents_if_unbatched(&state);
	}

	fn insert_child(&mut self, parent: NodeId, child: NodeId, index: usize) {
		let _guard = Suppression::new(&self.state);
		let mut state = self.state.borrow_mut();
		let Some(widget) = state.widgets.get_mut(&child) else {
			return;
		};
		widget.parent = Some(parent);
		let frame = widget.frame.clone();
		let rect = widget.rect;
		let overlay = widget.overlay.is_some();

		let Some(siblings) = state.widgets.get(&parent).map(|parent| &parent.children) else {
			return;
		};
		let index = index.min(siblings.len());
		// An overlay's frame is in its own window, so the overlays before
		// this child do not count towards where its frame goes.
		let position = if state.overlay_widgets == 0 {
			index
		} else {
			siblings[..index]
				.iter()
				.filter(|id| {
					state
						.widgets
						.get(id)
						.is_some_and(|widget| widget.overlay.is_none())
				})
				.count()
		};

		let Some(parent) = state.widgets.get_mut(&parent) else {
			return;
		};
		parent.children.insert(index, child);

		if !overlay {
			parent.content().put(&frame, rect, position, false);
		}

		self.update_scroll_extents_if_unbatched(&state);
		drop(state);
		self.refresh_if_unbatched();
	}

	fn remove_child(&mut self, parent: NodeId, child: NodeId) {
		let guard = Suppression::new(&self.state);
		let mut state = self.state.borrow_mut();
		let Some(widget) = state.widgets.get_mut(&child) else {
			return;
		};
		widget.parent = None;
		let frame = widget.frame.clone();
		// An overlay comes down now that it has no parent to show over.
		let overlay = widget.overlay.clone();
		// A subtree comes down children first. When the parent goes in the
		// same batch, the child's frame goes with the parent's, and GTK takes
		// the whole subtree off the screen at once instead of a frame at a
		// time.
		let with_parent = self.doomed.contains(&parent) && self.doomed.contains(&child);

		if let Some(parent) = state.widgets.get_mut(&parent) {
			if let Some(index) = parent.children.iter().rposition(|id| *id == child) {
				parent.children.remove(index);
			}

			if overlay.is_none()
				&& !with_parent
				&& let Some(content) = parent.content.get()
			{
				content.remove(&frame);
			}
		}

		if with_parent && overlay.is_none() {
			self.left_in_parent.insert(child);
		}

		if let Some(overlay) = overlay {
			state.overlays.retain(|id| *id != child);
			overlay.hide();
		}

		self.update_scroll_extents_if_unbatched(&state);
		drop(state);
		self.refresh_if_unbatched();
		drop(guard);
	}

	fn delete(&mut self, id: NodeId) {
		let guard = Suppression::new(&self.state);

		let removed = {
			let mut state = self.state.borrow_mut();
			state.overlays.retain(|overlay| *overlay != id);
			let removed = state.widgets.remove(&id);
			if removed
				.as_ref()
				.is_some_and(|widget| widget.overlay.is_some())
			{
				state.overlay_widgets = state.overlay_widgets.saturating_sub(1);
			}
			removed
		};

		if let Some(mut widget) = removed {
			stop(&mut widget);
			let left_in_parent = self.left_in_parent.remove(&id);

			if Pool::takes(&widget) {
				self.pool.pending.push((widget.kind, widget.frame.clone()));

				if !self.applying {
					self.pool.settle();
				}

			// A frame still in a tree would draw and take input until GTK
			// dropped it; one out of every tree does neither.
			} else if !left_in_parent && widget.frame.parent().is_some() {
				widget.frame.set_sensitive(false);
				widget.frame.set_visible(false);
			}

			if let Some(overlay) = widget.overlay.take() {
				overlay.close();
			}
		}

		drop(guard);
	}

	fn presents_overlays(&self) -> bool {
		true
	}

	fn popovers_stay_put(&self) -> bool {
		true
	}

	fn text_measurer(&self) -> SharedTextMeasurer {
		// Match the hinting GTK applies on the display that shows the tree,
		// or on the default display before any host exists.
		let host = self
			.state
			.borrow()
			.hosts
			.iter()
			.find_map(|host| host.frame.upgrade());
		Arc::new(host.map_or_else(
			|| GtkTextMeasurer::for_widget(&gtk::Label::new(None)),
			|frame| GtkTextMeasurer::for_widget(&frame),
		))
	}

	fn set_dark_mode(&mut self, dark: bool) {
		let _guard = Suppression::new(&self.state);
		self.state.borrow_mut().dark = Some(dark);
		// GTK's settings are display-wide by design; the host's explicit
		// appearance controls native widget chrome on this display.
		if let Some(settings) = gtk::Settings::default() {
			settings.set_gtk_application_prefer_dark_theme(dark);
		}

		restyle_all(&self.state.borrow());
		self.refresh();
	}
}

/// What to do with one overlay, worked out while the state is borrowed and
/// carried out once it is not: showing a window runs GTK's own callbacks.
enum Plan {
	Hide,
	Dialog {
		parent: gtk::Window,
		held: graphene::Rect,
		viewport: graphene::Size,
	},
	Hanging {
		below: Frame,
		rect: graphene::Rect,
	},
}

/// How many ancestors a node has.
fn depth(state: &State, mut id: NodeId) -> usize {
	let mut depth = 0;

	while let Some(parent) = state.widgets.get(&id).and_then(|widget| widget.parent) {
		depth += 1;
		id = parent;
	}

	depth
}

fn plan(state: &State, id: NodeId) -> Plan {
	let Some(widget) = state.widgets.get(&id) else {
		return Plan::Hide;
	};
	let open = widget
		.props
		.overlay
		.as_ref()
		.is_some_and(|overlay| overlay.open);
	let Some(parent) = widget.parent.and_then(|parent| state.widgets.get(&parent)) else {
		return Plan::Hide;
	};

	if !open || !interactive(state, id) {
		return Plan::Hide;
	}

	if widget.kind == NativeKind::Modal {
		let held = widget
			.children
			.iter()
			.filter_map(|child| state.widgets.get(child))
			.filter(|child| child.overlay.is_none() && child.props.hidden != Some(true))
			.map(|child| child.rect)
			.reduce(|held, rect| held.union(&rect));
		let window = parent
			.frame
			.root()
			.and_downcast::<gtk::Window>()
			.filter(WidgetExt::is_mapped);

		return match (held, window) {
			(Some(held), Some(parent)) if held.width() >= 1.0 && held.height() >= 1.0 => {
				Plan::Dialog {
					parent,
					held,
					viewport: graphene::Size::new(widget.rect.width(), widget.rect.height()),
				}
			}

			_ => Plan::Hide,
		};
	}

	// A popover's frame is measured from the viewport's corner: the root's,
	// or that of the overlay on screen the popover is inside.
	let mut below = parent;

	while below
		.overlay
		.as_ref()
		.is_none_or(|overlay| !overlay.is_shown())
	{
		let Some(next) = below.parent.and_then(|parent| state.widgets.get(&parent)) else {
			break;
		};
		below = next;
	}

	let rect = graphene::Rect::new(
		widget.rect.x() - below.rect.x(),
		widget.rect.y() - below.rect.y(),
		widget.rect.width(),
		widget.rect.height(),
	);

	if !below.frame.is_mapped() || rect.width() < 1.0 || rect.height() < 1.0 {
		return Plan::Hide;
	}

	Plan::Hanging {
		below: below.frame.clone(),
		rect,
	}
}

/// Shows each open `Modal` and `Popover` and takes down each closed one,
/// once the frames they hold are in place. An overlay needs a window: until
/// the tree it belongs to is in one, it stays down.
///
/// A popover opens on the main loop's next idle turn, once its place is
/// `settled`: the batch that opens it comes before the one that moves it to
/// its anchor. GTK takes a popover down again when the first place it is
/// given has no room for it.
fn refresh_overlays(shared: &Rc<RefCell<State>>, settled: bool) {
	let guard = Suppression::new(shared);
	let mut overlays = {
		let state = shared.borrow();
		state
			.widgets
			.iter()
			.filter(|(_, widget)| widget.overlay.is_some())
			.map(|(id, _)| (depth(&state, *id), *id))
			.collect::<Vec<_>>()
	};
	// An overlay inside another finds the outer one already on screen.
	overlays.sort_by_key(|(depth, _)| *depth);

	for (_, id) in overlays {
		let (plan, overlay, frame) = {
			let state = shared.borrow();
			let Some(widget) = state.widgets.get(&id) else {
				continue;
			};
			let Some(overlay) = widget.overlay.clone() else {
				continue;
			};
			(plan(&state, id), overlay, widget.frame.clone())
		};

		let opened = match plan {
			Plan::Hide => {
				overlay.hide();
				false
			}
			Plan::Dialog {
				parent,
				held,
				viewport,
			} => overlay.show_dialog(&parent, &frame, held, viewport),
			Plan::Hanging { .. } if !settled && !overlay.is_shown() => {
				open_settled(shared);
				false
			}
			Plan::Hanging { below, rect } => overlay.show_popover(&below, &frame, rect),
		};

		if !overlay.is_shown() {
			shared.borrow_mut().overlays.retain(|shown| *shown != id);
			continue;
		}

		if !opened {
			continue;
		}

		shared.borrow_mut().overlays.push(id);

		if let Some(root) = overlay.root() {
			watch(shared, &root);
		}

		if let Some(popover) = overlay.popover() {
			// Keys stay with a field above its list, also when an item is
			// clicked.
			let outside = initial_focus(&shared.borrow(), id)
				.is_some_and(|control| !control.is_ancestor(&popover));
			popover.set_can_focus(!outside);
		}

		focus_overlay(shared, id, &overlay);
		say_hint(&shared.borrow(), id);
	}

	drop(guard);
}

/// Has a screen reader say a hint that has just opened. Nothing in it takes
/// focus, so nobody would come to its words.
fn say_hint(state: &State, id: NodeId) {
	let Some(hint) = state.widgets.get(&id) else {
		return;
	};

	if hint.props.aria().role == Some(Role::Tooltip) {
		crate::accessibility::say(
			&hint.frame.clone().upcast(),
			&words(state, id),
			Live::Polite,
		);
	}
}

/// All the text inside a widget.
fn words(state: &State, id: NodeId) -> String {
	let children = state
		.widgets
		.get(&id)
		.map_or(&[][..], |widget| &widget.children);

	children
		.iter()
		.filter_map(|id| Some((id, &state.widgets.get(id)?.props)))
		.filter(|(_, props)| props.hidden != Some(true) && !props.aria().is_hidden())
		.map(|(id, props)| {
			props
				.spoken_text()
				.map_or_else(|| words(state, *id), str::to_owned)
		})
		.filter(|words| !words.is_empty())
		.collect::<Vec<_>>()
		.join(" ")
}

/// Opens the popovers that wait to open, on the main loop's next idle turn.
fn open_settled(shared: &Rc<RefCell<State>>) {
	if std::mem::replace(&mut shared.borrow_mut().opening, true) {
		return;
	}

	let weak = Rc::downgrade(shared);
	glib::idle_add_local_once(move || {
		if let Some(shared) = weak.upgrade() {
			shared.borrow_mut().opening = false;
			refresh_overlays(&shared, true);
		}
	});
}

/// The control an overlay's `initial_focus` names. It may be outside the
/// overlay: a field above its list of suggestions.
fn initial_focus(state: &State, id: NodeId) -> Option<gtk::Widget> {
	let overlay = state.widgets.get(&id)?.props.overlay.as_ref()?;
	let name = overlay.initial_focus.as_deref()?;

	state
		.widgets
		.values()
		.find(|widget| widget.props.id.as_deref() == Some(name))
		.map(|widget| widget.control.clone())
}

/// Moves focus into an overlay that has just opened: to the element its
/// `initial_focus` names, or else to the first control inside.
///
/// The move waits for the main loop's next idle turn, as a focus request
/// does, so the events it raises reach the application.
fn focus_overlay(shared: &Rc<RefCell<State>>, id: NodeId, overlay: &Overlay) {
	let state = Rc::downgrade(shared);
	let overlay = overlay.clone();
	glib::idle_add_local_once(move || {
		let Some(state) = state.upgrade() else {
			return;
		};
		let target = initial_focus(&state.borrow(), id);

		if !overlay.is_shown() {
			return;
		}

		match target {
			Some(control) => {
				if !holds_focus(&control) {
					control.grab_focus();
				}
			}
			None => overlay.focus_first(),
		}
	});
}

/// Offers a key to the application at the element with focus, and says
/// whether it took it.
fn offer_key(
	shared: &Rc<RefCell<State>>,
	window: &gtk::Window,
	key: gdk::Key,
	held: gdk::ModifierType,
) -> bool {
	let (listener, target) = {
		let state = shared.borrow();
		let Some(listener) = state.key_listener.clone() else {
			return false;
		};

		// Keys that write a character with an input method are the input
		// method's until it is done.
		if state.suppressed.get() || state.composing.get() {
			return false;
		}

		let Some(target) = focused(&state, window).filter(|id| interactive(&state, *id)) else {
			return false;
		};
		(listener, target)
	};
	let Some(press) = crate::keys::key_press(key, held) else {
		return false;
	};
	let taken = listener(target, &press) == EventOutcome::Handled;
	GtkBackend::refresh_state(shared);

	taken
}

/// The element with focus in a window. With none, the keys go to the
/// overlay on top, or else to the root.
fn focused(state: &State, window: &gtk::Window) -> Option<NodeId> {
	let mut around = Vec::new();
	let mut widget = GtkWindowExt::focus(window);

	while let Some(current) = widget {
		widget = current.parent();
		around.push(current);
	}

	state
		.widgets
		.iter()
		.filter_map(|(id, widget)| {
			let depth = around
				.iter()
				.position(|current| current == widget.frame.upcast_ref::<gtk::Widget>())?;
			Some((depth, *id))
		})
		.min_by_key(|(depth, _)| *depth)
		.map(|(_, id)| id)
		.or_else(|| top_overlay(state, window))
		.or_else(|| {
			state
				.hosts
				.iter()
				.find(|host| {
					host.frame.upgrade().is_some_and(|frame| {
						frame.root().as_ref() == Some(window.upcast_ref::<gtk::Root>())
					})
				})
				.and_then(|host| host.root)
		})
}

/// The overlay on top in a window: the last one opened whose keys and
/// presses that window takes.
fn top_overlay(state: &State, window: &gtk::Window) -> Option<NodeId> {
	state.overlays.iter().rev().copied().find(|id| {
		state
			.widgets
			.get(id)
			.and_then(|widget| widget.overlay.as_ref())
			.and_then(Overlay::root)
			.as_ref() == Some(window)
	})
}

/// Listens on a window for the application's keys, and for what asks its top
/// overlay to close: Escape, and a press outside a popover. Neither closes
/// anything. The application hears `Dismiss` and closes the overlay with its
/// next tree.
fn watch(shared: &Rc<RefCell<State>>, window: &gtk::Window) {
	{
		let mut state = shared.borrow_mut();
		state.watched.retain(|watched| watched.upgrade().is_some());

		if state
			.watched
			.iter()
			.any(|watched| watched.upgrade().as_ref() == Some(window))
		{
			return;
		}

		state.watched.push(window.downgrade());
	}
	let flag = shared.borrow().suppressed.clone();
	let key = gtk::EventControllerKey::new();
	key.set_propagation_phase(gtk::PropagationPhase::Capture);
	// A popover has a surface of its own, and a controller only hears keys
	// from its own surface unless told otherwise.
	key.set_propagation_limit(gtk::PropagationLimit::None);
	let weak = Rc::downgrade(shared);
	let key_flag = flag.clone();
	let key_window = window.downgrade();
	key.connect_key_pressed(move |_, key, _, held| {
		// The open list of a `Select` has its keys to itself: Escape closes
		// the list, and not the dialog the control is in.
		if key_window
			.upgrade()
			.and_then(|window| GtkWindowExt::focus(&window))
			.is_some_and(|focused| crate::select::in_open_list(&focused))
		{
			return glib::Propagation::Proceed;
		}

		if let (Some(state), Some(window)) = (weak.upgrade(), key_window.upgrade())
			&& offer_key(&state, &window, key, held)
		{
			return glib::Propagation::Stop;
		}

		if key != gdk::Key::Escape {
			return glib::Propagation::Proceed;
		}

		let top = weak.upgrade().and_then(|state| {
			let window = key_window.upgrade()?;
			top_overlay(&state.borrow(), &window)
		});
		let Some(top) = top else {
			return glib::Propagation::Proceed;
		};
		emit(&weak, &key_flag, top, NativeEvent::Dismiss);
		glib::Propagation::Stop
	});
	window.add_controller(key);

	let press = gtk::GestureClick::new();
	press.set_button(0);
	press.set_propagation_phase(gtk::PropagationPhase::Capture);
	let weak = Rc::downgrade(shared);
	let press_window = window.downgrade();
	press.connect_pressed(move |gesture, _, x, y| {
		let outside = weak.upgrade().and_then(|state| {
			let window = press_window.upgrade()?;
			let state = state.borrow();
			let top = top_overlay(&state, &window)?;
			let widget = state.widgets.get(&top)?;
			let popover = widget.overlay.as_ref()?.popover()?;
			let pressed = gesture.current_event().and_then(|event| event.surface());

			if pressed.is_some() && pressed == popover.surface() {
				return None;
			}

			// A press on the control a popover hangs from is that control's
			// to answer: it decides whether its popover stays.
			let anchor = widget
				.props
				.overlay
				.as_ref()
				.and_then(|overlay| overlay.anchor.as_deref())
				.and_then(|name| {
					state
						.widgets
						.values()
						.find(|widget| widget.props.id.as_deref() == Some(name))
				})
				.map(|anchor| anchor.frame.clone());
			let on_anchor = pressed == window.surface()
				&& anchor.is_some_and(|anchor| {
					window
						.pick(x, y, gtk::PickFlags::DEFAULT)
						.is_some_and(|picked| {
							picked == *anchor.upcast_ref::<gtk::Widget>()
								|| picked.is_ancestor(&anchor)
						})
				});

			(!on_anchor).then_some(top)
		});

		if let Some(top) = outside {
			emit(&weak, &flag, top, NativeEvent::Dismiss);
		}
	});
	window.add_controller(press);
	let weak = Rc::downgrade(shared);
	window.connect_realize(move |window| settle_pointer(&weak, window));

	if window.is_realized() {
		settle_pointer(&Rc::downgrade(shared), window);
	}
}

/// Keeps a popover's presses its own after the window below it is laid out.
///
/// GTK makes up a pointer movement after a layout, for controls that moved
/// under a resting pointer, and hands it out with the window's next events.
/// On X11 without a compositing window manager those events can come much
/// later, once the pointer is over a popover. GTK then takes the pointer for
/// being over the window, and the next press in the popover goes to what is
/// behind it. Asking for the window's events right after the layout hands
/// the movement out while it still holds.
fn settle_pointer(shared: &Weak<RefCell<State>>, window: &gtk::Window) {
	let Some(clock) = window.frame_clock() else {
		return;
	};
	let laid_out = Rc::new(Cell::new(true));
	let layout = Rc::clone(&laid_out);
	clock.connect_layout(move |_| layout.set(true));
	let weak = Weak::clone(shared);
	clock.connect_after_paint(move |clock| {
		let open = weak
			.upgrade()
			.is_some_and(|state| !state.borrow().overlays.is_empty());

		if open && laid_out.take() {
			clock.request_phase(gdk::FrameClockPhase::FLUSH_EVENTS);
		}
	});
}

fn sync_hosts(state: &mut State) {
	state.hosts.retain(|host| host.frame.upgrade().is_some());

	for host in &mut state.hosts {
		let Some(frame) = host.frame.upgrade() else {
			continue;
		};

		if host.root.is_some_and(|id| state.widgets.contains_key(&id)) {
			continue;
		}

		while let Some(child) = frame.first_child() {
			frame.remove(&child);
		}

		let root = state.widgets.iter().find_map(|(id, widget)| {
			(widget.parent.is_none() && widget.frame.parent().is_none()).then_some(*id)
		});
		host.root = root;

		if let Some(widget) = root.and_then(|id| state.widgets.get(&id)) {
			frame.put(&widget.frame, widget.rect, 0, false);
		}
	}
}

fn stop(widget: &mut Widget) {
	if let Some(source) = widget.animation.take() {
		source.remove();
	}

	if let Ok(spinner) = widget.control.clone().downcast::<gtk::Spinner>() {
		spinner.stop();
	}
}

/// Replaces a drawing's control when its label or explicit role now calls
/// for a different accessible role. GTK rejects role changes once assistive
/// technology has seen a widget; the control holds no state beyond its
/// drawing, which the next refresh restores.
fn update_vector_role(widget: &mut Widget) {
	let role = crate::vector::role(&widget.props);

	if widget.control.accessible_role() == role {
		return;
	}

	let control: gtk::Widget = crate::vector::Vector::new(role).upcast();
	control
		.style_context()
		.add_provider(widget.css(), gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
	widget.frame.remove(&widget.control);
	widget
		.frame
		.put(&control, graphene::Rect::new(0.0, 0.0, 0.0, 0.0), 0, true);
	widget.control = control;
}

fn update_scroll_extents(state: &State) {
	for widget in state
		.widgets
		.values()
		.filter(|widget| widget.kind == NativeKind::ScrollView)
	{
		let mut width = widget.rect.width();
		let mut height = widget.rect.height();

		for child in widget
			.children
			.iter()
			.filter_map(|id| state.widgets.get(id))
		{
			width = width.max(child.rect.x() + child.rect.width());
			height = height.max(child.rect.y() + child.rect.height());
		}
		widget
			.content()
			.set_extent(width.ceil() as i32, height.ceil() as i32);
	}
}

/// Scrolls each scroll view that was given a new offset, and returns the
/// ones that moved at once. An animated offset moves over a quarter second,
/// as on Android, and its scroll events arrive as it moves.
fn scroll_to_offsets(state: &mut State) -> Vec<NodeId> {
	let mut scrolled = std::mem::take(&mut state.scrolls);
	scrolled.retain(|id| {
		let Some(widget) = state.widgets.get(id) else {
			return false;
		};
		let (Some(offset), Some(scroll)) = (
			widget.props.scroll_offset,
			widget.control.downcast_ref::<gtk::ScrolledWindow>(),
		) else {
			return false;
		};
		let (width, height) = widget.content().extent().unwrap_or_default();
		let targets = [
			(scroll.hadjustment(), width, offset.x),
			(scroll.vadjustment(), height, offset.y),
		]
		.map(|(adjustment, extent, value)| {
			// The content's new extent reaches the adjustment when GTK next
			// allocates. Until then the old one would stop the scroll short.
			if adjustment.upper() < f64::from(extent) {
				adjustment.set_upper(f64::from(extent));
			}

			(adjustment, f64::from(value.max(0.0)))
		});

		widget.content().scroll(targets, offset.animated)
	});
	scrolled
}

fn configure(widget: &Widget, _dark: Option<bool>) {
	let props = &widget.props;
	let rtl = props.direction == Some(leptoskit_yoga::Direction::Rtl);

	if widget.kind == NativeKind::Modal {
		// The backdrop a modal draws on the web has no screen to cover: the
		// window is as large as what the modal holds.
		widget.frame.style(&NativeProps {
			background: None,
			..props.clone()
		});
	} else {
		widget.frame.style(props);
	}

	widget.control.set_direction(if rtl {
		gtk::TextDirection::Rtl
	} else {
		gtk::TextDirection::Ltr
	});

	// A drawing may paint past its frame, as on every platform, unless the
	// element clips; the frame's own style already decides that.
	if !matches!(
		widget.kind,
		NativeKind::View | NativeKind::Custom(_) | NativeKind::Vector
	) {
		widget.frame.set_overflow(gtk::Overflow::Hidden);
	}

	if !widget.styled.get() && needs_stylesheet(widget.kind, props) {
		widget
			.control
			.style_context()
			.add_provider(widget.css(), gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
		widget.styled.set(true);
	}

	if widget.styled.get() {
		let css = control_css(widget.kind, props);

		if *widget.css_text.borrow() != css {
			widget.css().load_from_data(&css);
			widget.css_text.replace(css);
		}
	}

	if let Some(text) = widget.control.downcast_ref::<crate::text::Text>() {
		configure_text(text, props);
	}

	if let Ok(button) = widget.control.clone().downcast::<gtk::Button>()
		&& widget.kind == NativeKind::Button
	{
		configure_button(&button, props);
	}

	if let Ok(entry) = widget.control.clone().downcast::<gtk::Entry>() {
		configure_entry(&entry, widget.kind, props, rtl);
	}

	if let Some(field) = widget.control.downcast_ref::<crate::field::Field>() {
		field.set_insets(field_insets(props));
	}

	if let Some(view) = text_view(widget) {
		configure_text_view(&view, props);
		widget.frame.set_direction(widget.control.direction());
		widget.frame.paint_text(|painter| {
			let hint = crate::text::TextContent {
				text: props.placeholder.clone().unwrap_or_default(),
				insets: area_insets(props),
				hint: true,
				..text_content(props)
			};
			painter.set_hint(hint, &view.buffer());
		});
	}

	if let Some(select) = widget.control.downcast_ref::<gtk::DropDown>() {
		crate::select::configure(select, props);
	}

	if let Some(color) = widget.control.downcast_ref::<gtk::ColorButton>() {
		crate::color::configure(color, props);
	}

	if let Ok(toggle) = widget.control.clone().downcast::<gtk::Switch>() {
		toggle.set_active(props.checked.unwrap_or(false));
		toggle.set_state(props.checked.unwrap_or(false));
	}

	if let Ok(toggle) = widget.control.clone().downcast::<gtk::CheckButton>() {
		toggle.set_active(props.checked.unwrap_or(false));
		toggle.set_inconsistent(props.indeterminate());

		if widget.kind == NativeKind::Radio {
			toggle.add_css_class("radio");
		}
	}

	if let Ok(scale) = widget.control.clone().downcast::<gtk::Scale>() {
		configure_scale(&scale, props);
	}

	if let (Ok(bar), Some(Progress::Determinate(value))) = (
		widget.control.clone().downcast::<gtk::ProgressBar>(),
		props.progress,
	) {
		bar.set_fraction(value.get());
	}

	if let Ok(picture) = widget.control.clone().downcast::<gtk::Picture>() {
		configure_picture(&picture, props);
	}

	if let Ok(vector) = widget.control.clone().downcast::<crate::vector::Vector>() {
		vector.set_drawing(props.drawing.as_ref());
	}

	describe(widget);
}

/// Tells a screen reader what the app calls the widget and says about it.
fn describe(widget: &Widget) {
	let props = &widget.props;
	// Toolkit label/title setters can replace accessibility names. Apply the
	// explicit application label last, after every native content setter.
	let spoken = spoken(widget);
	let label = props.accessibility_label.as_deref();
	spoken.update_property(&[gtk::accessible::Property::Label(
		label.unwrap_or(props.text.as_deref().unwrap_or("")),
	)]);
	// Newer GtkButton releases name themselves through a labelled-by
	// relation to their visible label, which outranks the label property.
	if label.is_some() {
		spoken.reset_relation(gtk::AccessibleRelation::LabelledBy);
	}
	// The task switcher lists a dialog by its title.
	if let Some(window) = spoken.downcast_ref::<gtk::Window>() {
		window.set_title(label);
	}

	let mut described = widget.described.borrow_mut();
	crate::accessibility::apply(&spoken, described.as_deref(), props, widget.kind);

	if described.as_deref() != props.aria.as_deref() {
		described.clone_from(&props.aria);
	}

	// The app's name for a picker stands in for what it shows, so that is said
	// beside it.
	let shown = match widget.kind {
		NativeKind::Select => widget.control.downcast_ref().map(crate::select::shown),
		NativeKind::ColorPicker => widget.control.downcast_ref().map(crate::color::hex),
		_ => None,
	};

	if let Some(shown) = shown {
		let description = props.aria().description.as_deref().unwrap_or_default();
		let gap = if shown.is_empty() || description.is_empty() {
			""
		} else {
			", "
		};
		spoken.update_property(&[gtk::accessible::Property::Description(&format!(
			"{shown}{gap}{description}"
		))]);
	}
}

/// The widget a screen reader meets for a node: the text inside a text area's
/// scrolled window, the window of a dialog, the button inside a colour picker,
/// and the control of all others.
fn spoken(widget: &Widget) -> gtk::Widget {
	if let Some(view) = text_view(widget) {
		return view.upcast();
	}

	if widget.kind == NativeKind::Modal
		&& let Some(window) = widget.overlay.as_ref().and_then(Overlay::window)
	{
		return window.upcast();
	}

	if widget.kind == NativeKind::ColorPicker
		&& let Some(button) = picker_button(widget.kind, &widget.control)
	{
		return button;
	}

	widget.control.clone()
}

/// The button inside a drop-down or a colour picker.
fn picker_button(kind: NativeKind, control: &gtk::Widget) -> Option<gtk::Widget> {
	matches!(kind, NativeKind::Select | NativeKind::ColorPicker)
		.then(|| control.first_child())
		.flatten()
}

/// Groups a radio with a hidden partner, which lets it be the only one of its
/// group and still turn off.
fn radio_anchor(control: &gtk::Widget) -> gtk::CheckButton {
	let anchor = gtk::CheckButton::new();
	control
		.clone()
		.downcast::<gtk::CheckButton>()
		.expect("radio is a check button")
		.set_group(Some(&anchor));
	anchor
}

/// A scrolled window showing `content`, which draws only what is in view.
fn scroll_view(content: &Frame) -> gtk::Widget {
	let scroll = gtk::ScrolledWindow::new();
	scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
	scroll.set_child(Some(content));

	if let Some(viewport) = scroll.child().and_downcast::<gtk::Viewport>() {
		content.draw_shown(&viewport);
	}

	scroll.upcast()
}

/// Whether a control needs its own stylesheet. Text sets its font and color
/// itself. A view draws neither, and the surface has already copied its
/// color and font to every element inside it. A view a plugin fills may
/// hold GTK widgets of its own, which inherit its color only through CSS.
fn needs_stylesheet(kind: NativeKind, props: &NativeProps) -> bool {
	match kind {
		NativeKind::Text
		| NativeKind::TextRun
		| NativeKind::View
		| NativeKind::Modal
		| NativeKind::Popover => false,
		NativeKind::Custom(_)
		| NativeKind::Scene3d
		| NativeKind::Canvas
		| NativeKind::Video
		| NativeKind::Camera
		| NativeKind::Map
		| NativeKind::LivePhoto
		| NativeKind::CanvistEditor => props.color.is_some(),
		_ => true,
	}
}

/// The application stylesheet for one control: its font and color, and the
/// theme chrome and minimum sizes that Yoga's frame replaces.
fn control_css(kind: NativeKind, props: &NativeProps) -> String {
	let mut css = format!(
		"* {{ font-family: Sans; font-size: {}px; font-weight: {}; font-style: {}; }}",
		props.text_style().font_size,
		props.text_style().font_weight.value(),
		if props.italic.unwrap_or(false) {
			"italic"
		} else {
			"normal"
		}
	);

	// GTK sets every line of a label to the line height, with the glyphs
	// centered in it as CSS does. Text fields keep their own height.
	if let Some(line_height) = props.text_style().line_height {
		write!(css, "label {{ line-height: {line_height}px; }}")
			.expect("formatting a String cannot fail");
	}

	if let Some(color) = props.color {
		write!(
			css,
			"* {{ color: rgba({},{},{},{}); }}",
			color.red(),
			color.green(),
			color.blue(),
			f32::from(color.alpha()) / 255.0
		)
		.expect("formatting a String cannot fail");
	}

	// The theme fills a control to suit its own text. An application's text
	// color goes with the page behind the control, so the page shows through.
	let own_text = props.color.is_some();

	// Yoga's frame replaces the least sizes of the theme.
	match kind {
		NativeKind::Select => css.push_str("button { min-height: 0; padding: 0 8px; }"),
		NativeKind::ColorPicker => {
			css.push_str("button { min-height: 0; min-width: 0; padding: 4px; }");
		}
		_ => {}
	}

	if kind == NativeKind::Pressable
		|| (matches!(kind, NativeKind::Button | NativeKind::Select) && props.is_custom_drawn())
	{
		css.push_str(
			"button { background: transparent; border: 0; box-shadow: none; padding: 0; }",
		);
	} else if matches!(kind, NativeKind::Button | NativeKind::Select) && own_text {
		css.push_str(
			"button { background: alpha(currentColor, 0.08); border-color: alpha(currentColor, \
			 0.3); box-shadow: none; text-shadow: none; } button:hover { background: \
			 alpha(currentColor, 0.14); } button:active { background: alpha(currentColor, 0.22); \
			 } button:disabled { opacity: 0.5; }",
		);
	}

	if kind == NativeKind::TextArea && props.is_custom_drawn() {
		css.push_str(
			"scrolledwindow, textview, textview text { background: transparent; border: 0; \
			 box-shadow: none; }",
		);
	} else if kind == NativeKind::TextArea && own_text {
		css.push_str(
			"textview, textview text { background: transparent; } scrolledwindow { outline: 1px \
			 solid alpha(currentColor, 0.3); outline-offset: -1px; }",
		);
	}

	if matches!(
		kind,
		NativeKind::TextInput | NativeKind::PasswordInput | NativeKind::NumberInput
	) {
		// Yoga sizes an input from its text. The theme's minimum (34px in
		// Adwaita) would make the entry taller than that frame and
		// center its text and placeholder below the visible area.
		// The space around the text is the text's own (`field_insets`).
		css.push_str("entry { min-height: 0; padding: 0; }");

		if props.is_custom_drawn() {
			css.push_str("entry { background: transparent; border: 0; box-shadow: none; }");
		} else if own_text {
			css.push_str(
				"entry { background: transparent; border-color: alpha(currentColor, 0.3); \
				 box-shadow: none; }",
			);
		}
	}

	if let Some(insets) = props.content_insets
		&& kind == NativeKind::Select
	{
		write!(
			css,
			"button {{ padding: {}px {}px {}px {}px; }}",
			insets.top, insets.right, insets.bottom, insets.left
		)
		.expect("formatting a String cannot fail");
	}

	if kind == NativeKind::Switch {
		// The shared primitive defaults to 40×24. Adapt GTK's CSS size
		// request, retaining native theme paint and hit testing, so this
		// normal portable size does not clip a 50px theme minimum.
		css.push_str(
			"switch { min-width: 0; min-height: 0; } switch slider { min-width: 18px; min-height: \
			 18px; }",
		);
	}

	css
}

fn configure_text(text: &crate::text::Text, props: &NativeProps) {
	text.set_content(text_content(props));
}

fn text_content(props: &NativeProps) -> crate::text::TextContent {
	let style = props.text_style();
	crate::text::TextContent {
		text: props.text.clone().unwrap_or_default(),
		font: crate::measure::font_with_italic(style, props.italic.unwrap_or(false)),
		line_height: style.line_height,
		align: props.text_align.unwrap_or_default(),
		color: props.color.map(crate::frame::rgba),
		insets: props.content_insets.unwrap_or_default(),
		hint: false,
	}
}

/// The space around the text of a field on one line: the app's own, or what
/// the theme leaves at the sides of a field that it draws.
fn field_insets(props: &NativeProps) -> Rect<f32> {
	props.content_insets.unwrap_or_else(|| {
		let side = if props.is_custom_drawn() { 0.0 } else { 8.0 };
		Rect {
			top: 0.0,
			right: side,
			bottom: 0.0,
			left: side,
		}
	})
}

/// The space around the text of a `TextArea`: the app's own, or some above
/// and below it.
fn area_insets(props: &NativeProps) -> Rect<f32> {
	props.content_insets.unwrap_or(Rect {
		top: 8.0,
		right: 0.0,
		bottom: 8.0,
		left: 0.0,
	})
}

fn configure_button(button: &gtk::Button, props: &NativeProps) {
	button.set_label(props.text.as_deref().unwrap_or(""));

	if let Some(label) = button.child().and_downcast::<gtk::Label>() {
		let alignment = props.text_align.unwrap_or(TextAlign::Center);
		label.set_xalign(match alignment {
			TextAlign::Start => 0.0,
			TextAlign::Center => 0.5,
			TextAlign::End => 1.0,
		});
		label.set_justify(match alignment {
			TextAlign::Start => gtk::Justification::Left,
			TextAlign::Center => gtk::Justification::Center,
			TextAlign::End => gtk::Justification::Right,
		});

		label.layout().set_auto_dir(false);
	}
}

/// The text view inside a `TextArea`'s scrolled window.
fn text_view(widget: &Widget) -> Option<gtk::TextView> {
	if widget.kind != NativeKind::TextArea {
		return None;
	}

	widget
		.control
		.downcast_ref::<gtk::ScrolledWindow>()?
		.child()?
		.downcast::<gtk::TextView>()
		.ok()
}

/// Applies a `TextArea`'s committed value and hints to its text view.
///
/// A text view has no placeholder of its own, so its frame draws it.
fn configure_text_view(view: &gtk::TextView, props: &NativeProps) {
	let buffer = view.buffer();
	let current = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);

	let value = props
		.field_text()
		.map_or_else(|| limited(&current, props.max_length), str::to_owned);

	if current != value {
		let position = caret_in(&current, buffer.cursor_position(), &value, view.is_focus());
		buffer.set_text(&value);
		buffer.place_cursor(&buffer.iter_at_offset(position));
	}

	view.set_justification(match props.text_align.unwrap_or_default() {
		TextAlign::Start => gtk::Justification::Left,
		TextAlign::Center => gtk::Justification::Center,
		TextAlign::End => gtk::Justification::Right,
	});

	let insets = area_insets(props);
	view.set_top_margin(insets.top.round() as i32);
	view.set_right_margin(insets.right.round() as i32);
	view.set_bottom_margin(insets.bottom.round() as i32);
	view.set_left_margin(insets.left.round() as i32);

	// A read-only field refuses edits but stays selectable and copyable.
	view.set_editable(props.read_only != Some(true));

	let mut hints = gtk::InputHints::NONE;

	match props.capitalize {
		Some(Capitalize::Words) => hints |= gtk::InputHints::UPPERCASE_WORDS,
		Some(Capitalize::Sentences) => hints |= gtk::InputHints::UPPERCASE_SENTENCES,
		Some(Capitalize::Characters) => hints |= gtk::InputHints::UPPERCASE_CHARS,
		Some(Capitalize::None) | None => {}
	}

	if props.autocorrect == Some(false) {
		hints |= gtk::InputHints::NO_SPELLCHECK;
	}

	view.set_input_hints(hints);
}

/// Where a field's caret goes when the app writes `new` in place of `old`,
/// in characters. A field nobody is `typing` in keeps it where it was, so a
/// long text still shows its start.
fn caret_in(old: &str, caret: i32, new: &str, typing: bool) -> i32 {
	let new = new.chars().collect::<Vec<_>>();
	let caret = usize::try_from(caret).unwrap_or_default();
	let caret = if typing {
		leptoskit_native::caret_in_new_text(&old.chars().collect::<Vec<_>>(), caret, &new)
	} else {
		caret.min(new.len())
	};

	i32::try_from(caret).unwrap_or(i32::MAX)
}

/// A text view cannot refuse an insertion, so a `max_length` field reports
/// its text cut to the limit; the commit that follows writes it back.
fn limited(text: &str, max_length: Option<usize>) -> String {
	match max_length {
		Some(max_length) => text.chars().take(max_length).collect(),
		None => text.to_owned(),
	}
}

fn configure_entry(entry: &gtk::Entry, kind: NativeKind, props: &NativeProps, rtl: bool) {
	let typed = entry.text();
	let value = props.field_text().unwrap_or(&typed);

	let physical = match props.text_align.unwrap_or_default() {
		TextAlign::Start => {
			if rtl {
				1.0
			} else {
				0.0
			}
		}
		TextAlign::Center => 0.5,
		TextAlign::End => {
			if rtl {
				0.0
			} else {
				1.0
			}
		}
	};

	// GtkText reverses xalign using its content's first strong direction,
	// which can differ from the declared Yoga direction. Compensate at
	// this native boundary so both Latin and Arabic honor logical start.
	let natural = if kind == NativeKind::PasswordInput {
		gtk::pango::Direction::Neutral
	} else {
		gtk::pango::find_base_dir(value)
	};

	let resolved_rtl = match natural {
		gtk::pango::Direction::Rtl => true,
		gtk::pango::Direction::Ltr => false,

		_ if entry.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) => entry
			.display()
			.default_seat()
			.and_then(|seat| seat.keyboard())
			.is_some_and(|keyboard| keyboard.direction() == gtk::pango::Direction::Rtl),

		_ => rtl,
	};

	// GTK 4.22 stopped mirroring `xalign` for right-to-left content, so the
	// compensation below would pin logical start to the left edge.
	let mirrors_xalign = gtk::minor_version() < 22;
	EntryExt::set_alignment(
		entry,
		if mirrors_xalign && resolved_rtl {
			1.0 - physical
		} else {
			physical
		},
	);

	if typed != value {
		let typing = entry.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN);
		let position = caret_in(&typed, entry.position(), value, typing);
		entry.set_text(value);
		entry.set_position(position);
	}

	entry.set_placeholder_text(props.placeholder.as_deref());

	// Keyboard shape becomes the field's input purpose, where GTK has one:
	// email, phone, URL, and the numeric family. Search has no distinct
	// purpose and keeps the default. GTK has no date or time purpose or
	// picker in an entry, so a date or time field is free text showing its
	// ISO format as the placeholder.
	if kind != NativeKind::PasswordInput {
		let purpose = match props.keyboard {
			Some(Keyboard::Email) => gtk::InputPurpose::Email,
			Some(Keyboard::Phone) => gtk::InputPurpose::Phone,
			Some(Keyboard::Url) => gtk::InputPurpose::Url,
			Some(Keyboard::Number) => gtk::InputPurpose::Digits,
			Some(Keyboard::Decimal) => gtk::InputPurpose::Number,
			Some(
				Keyboard::Text
				| Keyboard::Search
				| Keyboard::Date
				| Keyboard::Time
				| Keyboard::DateTime,
			)
			| None => gtk::InputPurpose::FreeForm,
		};

		entry.set_input_purpose(purpose);
	}

	// A read-only field refuses edits but stays selectable and copyable.
	entry.set_editable(props.read_only != Some(true));

	// The longest value the field accepts, the way HTML's `maxlength` behaves.
	if let Some(max_length) = props.max_length {
		entry.set_max_length(max_length as i32);
	} else {
		entry.set_max_length(0);
	}

	// Capitalization and spelling hints, combined into the input hints.
	let mut hints = gtk::InputHints::NONE;

	match props.capitalize {
		Some(Capitalize::Words) => hints |= gtk::InputHints::UPPERCASE_WORDS,
		Some(Capitalize::Sentences) => hints |= gtk::InputHints::UPPERCASE_SENTENCES,
		Some(Capitalize::Characters) => hints |= gtk::InputHints::UPPERCASE_CHARS,
		Some(Capitalize::None) | None => {}
	}

	if props.autocorrect == Some(false) {
		hints |= gtk::InputHints::NO_SPELLCHECK;
	}

	entry.set_input_hints(hints);
}

fn configure_scale(scale: &gtk::Scale, props: &NativeProps) {
	let slider = props.slider.unwrap_or_default();
	let increment = slider
		.step()
		.map_or(0.01, |step| step / (slider.max() - slider.min()));
	scale.set_increments(increment, (increment * 10.0).min(1.0));
	// A normalized GTK adjustment avoids overflow in native arithmetic for
	// otherwise valid finite shared ranges. Keyboard increments use f64
	// domain values in the capture controller below.
	scale.set_value((slider.value() - slider.min()) / (slider.max() - slider.min()));
	// Without words for it, a screen reader reads the normalized number.
	scale.update_property(&[gtk::accessible::Property::ValueText(
		&slider.value().to_string(),
	)]);
}

fn configure_picture(picture: &gtk::Picture, props: &NativeProps) {
	let file = props.source.as_deref().and_then(|source| {
		// `asset://` names a file in the `assets` folder beside the
		// executable, which `leptoskit build` fills from the app's own.
		if let Some(file) = leptoskit_native::asset::load_bundled(source, |path| {
			path.is_file().then(|| gtk::gio::File::for_path(path))
		}) {
			return file;
		}

		Some(if source.starts_with("file://") {
			gtk::gio::File::for_uri(source)
		} else {
			gtk::gio::File::for_path(source)
		})
	});

	let unchanged = match (picture.file(), file.as_ref()) {
		(Some(old), Some(new)) => old.equal(new),
		(None, None) => true,
		_ => false,
	};

	if !unchanged {
		picture.set_file(file.as_ref());
	}
}

/// Whether a person can change this kind of control, so that its native state
/// can differ from its props until the next refresh restores them.
const fn holds_user_state(kind: NativeKind) -> bool {
	matches!(
		kind,
		NativeKind::TextInput
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::TextArea
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::Select
			| NativeKind::ColorPicker
	)
}

/// Marks every widget for the next refresh to configure.
fn restyle_all(state: &State) {
	state
		.restyle
		.borrow_mut()
		.extend(state.widgets.keys().copied());
}

fn interactive(state: &State, mut id: NodeId) -> bool {
	loop {
		let Some(widget) = state.widgets.get(&id) else {
			return false;
		};

		if widget.props.enabled == Some(false) || widget.props.hidden == Some(true) {
			return false;
		}

		let Some(parent) = widget.parent else {
			return true;
		};
		id = parent;
	}
}

/// Delivers one widget's events to the listener.
fn emitter(state: &Rc<RefCell<State>>, id: NodeId) -> pointer::Emit {
	let weak = Rc::downgrade(state);
	let flag = state.borrow().suppressed.clone();

	Rc::new(move |event| emit(&weak, &flag, id, event))
}

fn emit(weak: &Weak<RefCell<State>>, flag: &Cell<bool>, id: NodeId, event: NativeEvent) {
	if flag.get() {
		return;
	}

	let Some(state) = weak.upgrade() else {
		return;
	};
	let listener = {
		let state = state.borrow();
		interactive(&state, id)
			.then(|| state.listener.clone())
			.flatten()
	};

	if let Some(listener) = listener {
		listener(id, event);
	}

	// Radio activation changes siblings before its signal arrives. Restore
	// the latest whole committed state after callbacks, including rejected
	// proposals and callbacks that replace or remove the original control.
	GtkBackend::refresh_state(&state);
}

fn connect(state: &Rc<RefCell<State>>, id: NodeId, widget: &Widget) {
	let weak = Rc::downgrade(state);
	let flag = state.borrow().suppressed.clone();
	let restyle = state.borrow().restyle.clone();
	let weak_map = weak.clone();
	let flag_map = flag.clone();
	widget.frame.set_map_listener(move |_| {
		// A widget mapped or unmapped while a batch applies is configured
		// once the batch refreshes.
		restyle.borrow_mut().insert(id);

		if flag_map.get() {
			return;
		}
		if let Some(state) = weak_map.upgrade() {
			GtkBackend::refresh_state(&state);
		}
	});

	connect_proposals(state, id, widget, &weak, &flag);
	connect_pickers(id, widget, &weak, &flag);

	if matches!(
		widget.kind,
		NativeKind::Button
			| NativeKind::Pressable
			| NativeKind::TextInput
			| NativeKind::TextArea
			| NativeKind::PasswordInput
			| NativeKind::NumberInput
			| NativeKind::Switch
			| NativeKind::Checkbox
			| NativeKind::Radio
			| NativeKind::Slider
			| NativeKind::Select
			| NativeKind::ColorPicker
	) {
		let focus = gtk::EventControllerFocus::new();
		let weak_focus = weak.clone();
		let flag_focus = flag.clone();
		focus.connect_enter(move |focus| emit_focus(&weak_focus, &flag_focus, id, focus, true));
		let weak_focus = weak.clone();
		let flag_focus = flag.clone();
		focus.connect_leave(move |focus| emit_focus(&weak_focus, &flag_focus, id, focus, false));

		widget.control.add_controller(focus);
	}

	if matches!(widget.kind, NativeKind::Radio | NativeKind::Slider) {
		let key = gtk::EventControllerKey::new();
		key.set_propagation_phase(gtk::PropagationPhase::Capture);
		key.connect_key_pressed(move |_, key, _, _| {
			let Some(state) = weak.upgrade() else {
				return glib::Propagation::Proceed;
			};
			let proposal = key_proposal(&state.borrow(), id, key);

			if let Some((target, event, control)) = proposal {
				control.grab_focus();
				emit(&weak, &flag, target, event);
				return glib::Propagation::Stop;
			}

			glib::Propagation::Proceed
		});
		widget.control.add_controller(key);
	}
}

/// Tells the app that an element took or lost focus.
///
/// A batch moves focus itself when it closes a popover, and no listener runs
/// inside a batch. The app then hears of it on the main loop's next idle
/// turn, if it still holds.
fn emit_focus(
	weak: &Weak<RefCell<State>>,
	flag: &Rc<Cell<bool>>,
	id: NodeId,
	controller: &gtk::EventControllerFocus,
	focused: bool,
) {
	let event = if focused {
		NativeEvent::Focus
	} else {
		NativeEvent::Blur
	};

	if !flag.get() {
		emit(weak, flag, id, event);
		return;
	}

	let (weak, flag) = (weak.clone(), flag.clone());
	let controller = controller.clone();
	glib::idle_add_local_once(move || {
		if controller.contains_focus() == focused {
			emit(&weak, &flag, id, event);
		}
	});
}

/// Turns each native control's own value signals into shared event
/// proposals.
fn connect_proposals(
	state: &Rc<RefCell<State>>,
	id: NodeId,
	widget: &Widget,
	weak: &Weak<RefCell<State>>,
	flag: &Rc<Cell<bool>>,
) {
	if let Ok(button) = widget.control.clone().downcast::<gtk::Button>() {
		let weak_click = weak.clone();
		let flag_click = flag.clone();
		button.connect_clicked(move |_| emit(&weak_click, &flag_click, id, NativeEvent::Press));
		// GTK marks a button `:active` while a pointer holds it and while a
		// key activates it, the state its theme draws as pressed.
		let weak = weak.clone();
		let flag = flag.clone();
		button.connect_state_flags_changed(move |button, previous| {
			let active = button.state_flags().contains(gtk::StateFlags::ACTIVE);

			if active != previous.contains(gtk::StateFlags::ACTIVE) {
				let event = if active {
					NativeEvent::PressIn
				} else {
					NativeEvent::PressOut
				};

				emit(&weak, &flag, id, event);
			}
		});
	}

	if let Ok(entry) = widget.control.clone().downcast::<gtk::Entry>() {
		if let Some(text) = entry.delegate().and_downcast::<gtk::Text>() {
			let composing = Rc::clone(&state.borrow().composing);
			text.connect_preedit_changed(move |_, preedit| composing.set(!preedit.is_empty()));
		}

		let weak = weak.clone();
		let flag = flag.clone();
		entry.connect_changed(move |entry| {
			emit(
				&weak,
				&flag,
				id,
				NativeEvent::Change {
					value: entry.text().to_string(),
				},
			);
		});
		let weak = Rc::downgrade(state);
		let flag = state.borrow().suppressed.clone();
		entry.connect_activate(move |entry| {
			emit(
				&weak,
				&flag,
				id,
				NativeEvent::Submit {
					value: entry.text().to_string(),
				},
			);
		});
	}

	if let Some(view) = text_view(widget) {
		let composing = Rc::clone(&state.borrow().composing);
		view.connect_preedit_changed(move |_, preedit| composing.set(!preedit.is_empty()));
		let weak = weak.clone();
		let flag = flag.clone();
		let state = Rc::downgrade(state);
		view.buffer().connect_changed(move |buffer| {
			// A commit writing the value holds the state; it is not a
			// proposal.
			if flag.get() {
				return;
			}

			let max_length = state.upgrade().and_then(|state| {
				state
					.borrow()
					.widgets
					.get(&id)
					.and_then(|widget| widget.props.max_length)
			});
			let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
			emit(
				&weak,
				&flag,
				id,
				NativeEvent::Change {
					value: limited(&text, max_length),
				},
			);
		});
	}

	if let Ok(toggle) = widget.control.clone().downcast::<gtk::Switch>() {
		let weak = weak.clone();
		let flag = flag.clone();
		toggle.connect_state_set(move |_, value| {
			emit(&weak, &flag, id, NativeEvent::Toggle { checked: value });
			glib::Propagation::Stop
		});
	}

	if let Ok(toggle) = widget.control.clone().downcast::<gtk::CheckButton>() {
		let weak = weak.clone();
		let flag = flag.clone();
		let radio = widget.kind == NativeKind::Radio;
		toggle.connect_toggled(move |toggle| {
			if !radio || toggle.is_active() {
				emit(
					&weak,
					&flag,
					id,
					NativeEvent::Toggle {
						checked: toggle.is_active(),
					},
				);
			}
		});
	}

	if let Ok(scale) = widget.control.clone().downcast::<gtk::Scale>() {
		let weak = weak.clone();
		let flag = flag.clone();
		scale.connect_value_changed(move |scale| {
			if flag.get() {
				return;
			}

			let slider = weak.upgrade().and_then(|state| {
				state
					.borrow()
					.widgets
					.get(&id)
					.map(|widget| widget.props.slider.unwrap_or_default())
			});

			if let Some(slider) = slider
				&& let Some(value) = slider.proposed_value(
					scale
						.value()
						.mul_add(slider.max() - slider.min(), slider.min()),
				) {
				emit(&weak, &flag, id, NativeEvent::ValueChange { value });
			}
		});
	}

	if let Ok(scroll) = widget.control.clone().downcast::<gtk::ScrolledWindow>()
		&& widget.kind == NativeKind::ScrollView
	{
		for adjustment in [scroll.hadjustment(), scroll.vadjustment()] {
			let weak = weak.clone();
			let flag = flag.clone();
			let scroll = scroll.downgrade();
			adjustment.connect_value_changed(move |_| {
				if let Some(scroll) = scroll.upgrade() {
					emit(
						&weak,
						&flag,
						id,
						NativeEvent::Scroll {
							offset_x: scroll.hadjustment().value() as f32,
							offset_y: scroll.vadjustment().value() as f32,
						},
					);
				}
			});
		}
	}
}

/// Turns a choice in a list or a colour dialog into a proposal.
fn connect_pickers(
	id: NodeId,
	widget: &Widget,
	weak: &Weak<RefCell<State>>,
	flag: &Rc<Cell<bool>>,
) {
	let weak = weak.clone();
	let flag = Rc::clone(flag);
	let propose = move |value| emit(&weak, &flag, id, NativeEvent::Change { value });

	if let Some(select) = widget.control.downcast_ref::<gtk::DropDown>() {
		select.connect_selected_notify(move |select| {
			if let Some(value) = crate::select::proposed(select) {
				propose(value);
			}
		});
	} else if let Some(color) = widget.control.downcast_ref::<gtk::ColorButton>() {
		color.connect_color_set(move |color| propose(crate::color::hex(color)));
	}
}

fn key_proposal(
	state: &State,
	id: NodeId,
	key: gdk::Key,
) -> Option<(NodeId, NativeEvent, gtk::Widget)> {
	let widget = state.widgets.get(&id)?;

	if !interactive(state, id) {
		return None;
	}

	let rtl = widget.props.direction == Some(leptoskit_yoga::Direction::Rtl);
	let forward =
		key == gdk::Key::Down || key == if rtl { gdk::Key::Left } else { gdk::Key::Right };
	let backward = key == gdk::Key::Up || key == if rtl { gdk::Key::Right } else { gdk::Key::Left };

	if widget.kind == NativeKind::Slider {
		let slider = widget.props.slider.unwrap_or_default();
		let increment = slider
			.step()
			.unwrap_or((slider.max() - slider.min()) / 100.0);

		let value = match key {
			gdk::Key::Home => slider.min(),
			gdk::Key::End => slider.max(),
			gdk::Key::Up => slider.value() + increment,

			gdk::Key::Left if rtl => slider.value() + increment,

			gdk::Key::Right if !rtl => slider.value() + increment,
			gdk::Key::Down | gdk::Key::Left | gdk::Key::Right => slider.value() - increment,
			_ => return None,
		};
		return Some((
			id,
			NativeEvent::ValueChange {
				value: slider.proposed_value(value)?,
			},
			widget.control.clone(),
		));
	}

	if widget.kind != NativeKind::Radio || (!forward && !backward) {
		return None;
	}

	let group = widget.props.radio_group.as_ref()?;
	let mut root = id;

	while let Some(parent) = state.widgets.get(&root).and_then(|widget| widget.parent) {
		root = parent;
	}

	let mut members = Vec::new();
	collect_radios(state, root, group, &mut members);
	let current = members.iter().position(|member| *member == id)?;
	let next = if forward {
		(current + 1) % members.len()
	} else {
		(current + members.len() - 1) % members.len()
	};

	let target = members[next];
	Some((
		target,
		NativeEvent::Toggle { checked: true },
		state.widgets.get(&target)?.control.clone(),
	))
}

fn collect_radios(
	state: &State,
	id: NodeId,
	group: &leptoskit_native::RadioGroup,
	members: &mut Vec<NodeId>,
) {
	let Some(widget) = state.widgets.get(&id) else {
		return;
	};

	if widget.kind == NativeKind::Radio
		&& widget.props.radio_group.as_ref() == Some(group)
		&& interactive(state, id)
	{
		members.push(id);
	}

	for child in &widget.children {
		collect_radios(state, *child, group, members);
	}
}

fn collect_visible_group(state: &State, id: NodeId, group: &str, members: &mut Vec<NodeId>) {
	let Some(widget) = state.widgets.get(&id) else {
		return;
	};

	if widget.props.hidden == Some(true) {
		return;
	}

	if widget.kind == NativeKind::Radio
		&& widget
			.props
			.radio_group
			.as_ref()
			.is_some_and(|name| name.name() == group)
	{
		members.push(id);
	}

	for child in &widget.children {
		collect_visible_group(state, *child, group, members);
	}
}

fn arm_timer(state: &Rc<RefCell<State>>, decision: PointerDecision, now: u64) {
	let mut borrowed = state.borrow_mut();

	if let Some(source) = borrowed.gesture_timer.take() {
		source.remove();
	}

	let Some(at) = decision.deadline_ms else {
		return;
	};
	let wait = at.saturating_sub(now);

	if wait == 0 {
		return;
	}

	let clock = borrowed.clock.clone();
	let weak = Rc::downgrade(state);
	drop(borrowed);
	let source = glib::timeout_add_local(Duration::from_millis(wait), move || {
		if let Some(clock) = clock.clone() {
			let decision = clock(at);

			if let Some(state) = weak.upgrade() {
				arm_timer(&state, decision, at);
			}
		}

		glib::ControlFlow::Break
	});
	state.borrow_mut().gesture_timer = Some(source);
}

fn pointer_sample(event: &gdk::Event) -> Option<PointerSample> {
	let phase = phase_of(event.event_type())?;
	let (x, y) = event.position()?;

	let kind = match event.event_type() {
		gdk::EventType::TouchBegin
		| gdk::EventType::TouchUpdate
		| gdk::EventType::TouchEnd
		| gdk::EventType::TouchCancel => PointerKind::Touch,
		_ => PointerKind::Mouse,
	};

	let id = 1;
	Some(PointerSample::new(id, phase, x as f32, y as f32, u64::from(event.time())).kind(kind))
}

fn phase_of(kind: gdk::EventType) -> Option<PointerPhase> {
	match kind {
		gdk::EventType::ButtonPress | gdk::EventType::TouchBegin => Some(PointerPhase::Down),
		gdk::EventType::MotionNotify | gdk::EventType::TouchUpdate => Some(PointerPhase::Move),
		gdk::EventType::ButtonRelease | gdk::EventType::TouchEnd => Some(PointerPhase::Up),
		gdk::EventType::TouchCancel | gdk::EventType::GrabBroken => Some(PointerPhase::Cancel),
		_ => None,
	}
}

#[cfg(test)]
mod phase_tests {
	use gtk::gdk::EventType;
	use leptoskit_native::PointerPhase;

	use super::phase_of;

	#[test]
	fn pointer_phases_cover_mouse_and_touch() {
		assert_eq!(phase_of(EventType::ButtonPress), Some(PointerPhase::Down));
		assert_eq!(phase_of(EventType::TouchBegin), Some(PointerPhase::Down));
		assert_eq!(phase_of(EventType::MotionNotify), Some(PointerPhase::Move));
		assert_eq!(phase_of(EventType::TouchUpdate), Some(PointerPhase::Move));
		assert_eq!(phase_of(EventType::ButtonRelease), Some(PointerPhase::Up));
		assert_eq!(phase_of(EventType::TouchEnd), Some(PointerPhase::Up));
		assert_eq!(phase_of(EventType::TouchCancel), Some(PointerPhase::Cancel));
		assert_eq!(phase_of(EventType::GrabBroken), Some(PointerPhase::Cancel));

		assert_eq!(phase_of(EventType::Delete), None);
	}
}

#[cfg(test)]
mod gtk_tests {
	mod field_presses;

	use std::cell::RefCell;
	use std::rc::Rc;
	use std::slice;
	use std::time::Duration;
	use std::time::Instant;

	use gtk::ffi::GTK_ACCESSIBLE_PROPERTY_DESCRIPTION as DESCRIPTION;
	use gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL as LABEL;
	use gtk::ffi::GTK_ACCESSIBLE_PROPERTY_VALUE_TEXT as VALUE_TEXT;
	use gtk::glib::translate::Stash;
	use gtk::glib::translate::ToGlibPtr;
	use gtk::glib::translate::from_glib_full;
	use gtk::prelude::*;
	use leptoskit_native::Color;
	use leptoskit_native::Element;
	use leptoskit_native::EventOutcome;
	use leptoskit_native::KeyPress;
	use leptoskit_native::Mutation;
	use leptoskit_native::MutationList;
	use leptoskit_native::NativeBackend;
	use leptoskit_native::NativeEvent;
	use leptoskit_native::NativeKind;
	use leptoskit_native::NativeProps;
	use leptoskit_native::NativeSurface;
	use leptoskit_native::RadioGroup;
	use leptoskit_native::Role;
	use leptoskit_native::SelectOption;
	use leptoskit_native::SliderState;
	use leptoskit_native::components::ActivityIndicator;
	use leptoskit_native::components::AlertDialog;
	use leptoskit_native::components::Button;
	use leptoskit_native::components::Checkbox;
	use leptoskit_native::components::ColorPicker;
	use leptoskit_native::components::Modal;
	use leptoskit_native::components::Popover;
	use leptoskit_native::components::Radio;
	use leptoskit_native::components::Select;
	use leptoskit_native::components::Slider;
	use leptoskit_native::components::Text;
	use leptoskit_native::components::TextArea;
	use leptoskit_native::components::TextInput;
	use leptoskit_native::components::View;
	use leptoskit_native::shortcut::Shortcut;
	use leptoskit_native::shortcut::use_shortcut;
	use leptoskit_yoga::NodeId;
	use leptoskit_yoga::Rect;
	use leptoskit_yoga::Yoga;

	use super::GtkBackend;
	use crate::frame::Frame;

	fn batch(backend: &mut GtkBackend, mutations: impl IntoIterator<Item = Mutation>) {
		let mut list = MutationList::new();

		for mutation in mutations {
			list.push(mutation);
		}

		backend.apply(&list);
	}

	fn create(id: NodeId, kind: NativeKind, props: NativeProps) -> Mutation {
		Mutation::Create {
			id,
			kind,
			props: Box::new(props),
		}
	}

	/// Takes `id`, `parent`'s child, down the way the surface does: off its
	/// parent, then deleted.
	fn remove(parent: NodeId, id: NodeId) -> [Mutation; 2] {
		[
			Mutation::RemoveChild { parent, child: id },
			Mutation::Delete { id },
		]
	}

	/// GTK runs on the thread that started it, so one test runs every
	/// check that needs it.
	#[test]
	fn gtk_widgets() {
		// GTK needs a display, which a plain `cargo test` may not have.
		if gtk::init().is_err() {
			return;
		}

		a_reused_frame_keeps_nothing_of_its_last_node();
		a_widget_hears_the_pointer_while_its_props_ask();
		a_scrolled_list_draws_the_rows_it_shows();
		an_animated_scroll_moves_over_several_frames();
		the_text_size_follows_the_font_resolution();
		a_field_without_a_text_keeps_what_the_person_typed();
		a_field_keeps_its_caret_when_the_app_rewrites_the_text();
		a_spinner_reads_as_progress_unless_it_has_a_role();
		a_dialog_reads_its_title_when_it_opens();
		a_text_area_has_its_name_where_the_text_is();
		a_half_ticked_box_reads_as_neither();
		a_button_says_that_it_is_pressed();
		a_slider_and_a_radio_leave_the_words_to_the_app();
		a_select_proposes_only_what_a_person_chooses();
		a_color_picker_shows_the_apps_color();
		text_keeps_the_space_around_it();
		field_presses::a_press_anywhere_in_a_field_reaches_its_text();
		an_empty_text_area_shows_its_placeholder();
		plain_controls_can_be_read_on_the_apps_page();
		keys_reach_the_app_before_the_control();
		a_popover_opens_beside_its_anchor_every_time();
		a_list_leaves_the_field_it_hangs_from_alone();
		the_app_hears_of_focus_a_closed_popover_gives_back();
		a_stopped_application_says_why_until_it_is_closed();
	}

	fn a_stopped_application_says_why_until_it_is_closed() {
		let said = Rc::new(RefCell::new(None));
		let reader = Rc::clone(&said);
		gtk::glib::idle_add_local_once(move || {
			let dialog = gtk::Window::list_toplevels()
				.into_iter()
				.find_map(|window| window.downcast::<gtk::MessageDialog>().ok())
				.unwrap();
			reader.replace(Some((dialog.text(), dialog.secondary_text())));
			dialog.response(gtk::ResponseType::Close);
		});
		crate::show_stopped("Stopped App", "The list ran out of memory.");
		assert_eq!(
			said.take(),
			Some((
				Some("Stopped App".into()),
				Some("The list ran out of memory.".into())
			))
		);
	}

	fn keys_reach_the_app_before_the_control() {
		let owner = leptoskit_native::reactive::Owner::new();
		let heard = Rc::new(RefCell::new(Vec::new()));
		let mut surface = NativeSurface::new(GtkBackend::new());
		surface.set_viewport(200.0, 200.0);
		surface.set_root(
			&View()
				.child(Button("Tab").on_key(|key| {
					if key.key == "ArrowRight" {
						EventOutcome::Handled
					} else {
						EventOutcome::Unhandled
					}
				}))
				.child(TextInput().aria_label("Name")),
		);
		let root = surface.root().expect("the tree has a root");
		let [button, field] = surface.children(root).to_vec()[..] else {
			panic!("the root has two children");
		};
		let surface = Rc::new(surface);
		let window = surface
			.backend()
			.open_window(root, "Keys", 200, 200)
			.expect("the root has a frame");
		let (log, weak) = (Rc::clone(&heard), Rc::downgrade(&surface));
		surface.backend().set_key_listener(move |id, key| {
			log.borrow_mut().push((id, key.clone()));
			weak.upgrade().map_or(EventOutcome::Unhandled, |surface| {
				surface.dispatch_event(id, &NativeEvent::Key(key.clone()))
			})
		});
		let controllers = window.observe_controllers();
		let keys = (0..controllers.n_items())
			.find_map(|index| {
				controllers
					.item(index)
					.and_downcast::<gtk::EventControllerKey>()
					.filter(|keys| keys.propagation_phase() == gtk::PropagationPhase::Capture)
			})
			.expect("the window listens for keys");
		assert_eq!(
			keys.propagation_limit(),
			gtk::PropagationLimit::None,
			"keys pressed in a popover reach the app too"
		);
		let press = |key: gtk::gdk::Key, held: gtk::gdk::ModifierType| {
			keys.emit_by_name::<bool>("key-pressed", &[&key, &0_u32, &held])
		};
		let none = gtk::gdk::ModifierType::empty();

		control::<gtk::Button>(surface.backend(), button).grab_focus();
		assert!(press(gtk::gdk::Key::Right, none));
		assert!(!press(gtk::gdk::Key::Left, none));

		control::<gtk::Entry>(surface.backend(), field).grab_focus();
		assert!(!press(gtk::gdk::Key::a, none));
		owner.with(|| {
			use_shortcut(Shortcut::primary("k"), || ());
		});
		assert!(press(
			gtk::gdk::Key::k,
			gtk::gdk::ModifierType::CONTROL_MASK
		));

		// Text an input method is still writing is not the app's yet.
		let text = control::<gtk::Entry>(surface.backend(), field)
			.delegate()
			.and_downcast::<gtk::Text>()
			.expect("an entry writes in a text");
		text.emit_by_name::<()>("preedit-changed", &[&"か"]);
		assert!(!press(
			gtk::gdk::Key::k,
			gtk::gdk::ModifierType::CONTROL_MASK
		));
		text.emit_by_name::<()>("preedit-changed", &[&""]);

		GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
		assert!(!press(gtk::gdk::Key::Shift_L, none));
		assert!(!press(gtk::gdk::Key::Escape, none));

		assert_eq!(
			*heard.borrow(),
			[
				(button, KeyPress::new("ArrowRight")),
				(button, KeyPress::new("ArrowLeft")),
				(field, KeyPress::new("a")),
				(field, KeyPress::new("k").ctrl()),
				(root, KeyPress::new("Escape")),
			]
		);

		window.destroy();
		owner.cleanup();
	}

	/// A popover that opens again has been laid out in its parent's corner
	/// while it was closed. GTK must hear only of its place by the anchor.
	fn a_popover_opens_beside_its_anchor_every_time() {
		let tree = |open: bool| {
			View()
				.class("p-6")
				.child(Button("Account").id("account"))
				.child(View().child(
					Popover("account", open).child(Button("Sign out").class("h-[30px] w-[80px]")),
				))
		};
		let mut surface = NativeSurface::new(GtkBackend::new());
		surface.set_viewport(300.0, 300.0);
		surface.set_root(&tree(false));
		let root = surface.root().expect("the tree has a root");
		let popover = surface.children(surface.children(root)[1])[0];
		let window = surface
			.backend()
			.open_window(root, "Menu", 300, 300)
			.expect("the root has a frame");
		let shown = surface
			.backend()
			.overlay_popover(popover)
			.expect("a popover shows in one");
		let places = Rc::new(RefCell::new(Vec::new()));
		let seen = Rc::clone(&places);
		shown.connect_visible_notify(move |popover| {
			if popover.is_visible() {
				seen.borrow_mut().push(popover.pointing_to().1);
			}
		});
		let main = gtk::glib::MainContext::default();

		for _ in 0..2 {
			for open in [true, false] {
				surface.set_root(&tree(open));
				let end = Instant::now() + Duration::from_secs(5);

				while surface.backend().overlay_shown(popover) != Some(open) {
					assert!(Instant::now() < end, "the popover is open: {open}");
					main.iteration(false);
				}
			}
		}

		let places = places.borrow();
		assert_eq!(places.len(), 2);
		assert_eq!(places[0], places[1]);
		assert!(places[0].y() > 24, "below the button: {:?}", places[0]);

		window.destroy();
	}

	/// A list of suggestions opens under the field being typed in. The field
	/// keeps its caret, and the list hears its own presses.
	fn a_list_leaves_the_field_it_hangs_from_alone() {
		let tree = |open: bool| {
			View()
				.class("p-6")
				.child(TextInput().id("city").aria_label("City").value("b"))
				.child(
					Popover("city", open)
						.initial_focus("city")
						.child(Button("Bergen").class("h-[30px] w-[80px]")),
				)
		};
		let mut surface = NativeSurface::new(GtkBackend::new());
		surface.set_viewport(300.0, 300.0);
		surface.set_root(&tree(false));
		let root = surface.root().expect("the tree has a root");
		let &[field, popover] = surface.children(root) else {
			panic!("the root has two children");
		};
		let window = surface
			.backend()
			.open_window(root, "Cities", 300, 300)
			.expect("the root has a frame");
		let entry = control::<gtk::Entry>(surface.backend(), field);
		entry.grab_focus();
		entry.set_position(1);
		let steps = Rc::new(RefCell::new(Vec::new()));
		let clock = window.frame_clock().expect("the window is on screen");
		let log = Rc::clone(&steps);
		clock.connect_layout(move |_| log.borrow_mut().push("layout"));
		let log = Rc::clone(&steps);
		clock.connect_flush_events(move |_| log.borrow_mut().push("events"));
		surface.set_root(&tree(true));
		let main = gtk::glib::MainContext::default();
		let wait = |until: &dyn Fn() -> bool, what: &str| {
			let end = Instant::now() + Duration::from_secs(5);

			while !until() {
				assert!(Instant::now() < end, "{what}");
				main.iteration(false);
			}
		};
		wait(
			&|| surface.backend().overlay_shown(popover) == Some(true),
			"the list opens",
		);
		wait(&|| !main.pending(), "the window comes to rest");
		assert_eq!(entry.selection_bounds(), None);
		assert_eq!(entry.position(), 1);
		assert!(super::holds_focus(entry.upcast_ref()));
		let option = surface.children(popover)[0];
		assert!(!control::<gtk::Button>(surface.backend(), option).grab_focus());
		assert!(super::holds_focus(entry.upcast_ref()));

		steps.borrow_mut().clear();
		window
			.child()
			.expect("the window shows the root")
			.queue_resize();
		wait(
			&|| steps.borrow().ends_with(&["layout", "events"]),
			"the window's events follow its layout",
		);

		window.destroy();
	}

	/// Closing a popover gives focus back to what had it, and the app hears of
	/// that as it does of focus the person moves.
	fn the_app_hears_of_focus_a_closed_popover_gives_back() {
		let tree = |open: bool| {
			View()
				.class("p-6")
				.child(Button("Account").id("account"))
				.child(
					Popover("account", open).child(Button("Sign out").class("h-[30px] w-[80px]")),
				)
		};
		let mut surface = NativeSurface::new(GtkBackend::new());
		surface.set_viewport(300.0, 300.0);
		surface.set_root(&tree(false));
		let root = surface.root().expect("the tree has a root");
		let &[account, popover] = surface.children(root) else {
			panic!("the root has two children");
		};
		let window = surface
			.backend()
			.open_window(root, "Menu", 300, 300)
			.expect("the root has a frame");
		let item = surface.children(popover)[0];
		let heard = Rc::new(RefCell::new(Vec::new()));
		let log = Rc::clone(&heard);
		surface.backend().set_event_listener(move |id, event| {
			log.borrow_mut().push((id, event));
		});
		let until_focus_is_on = |id: NodeId| {
			let end = Instant::now() + Duration::from_secs(5);

			while heard.borrow().last() != Some(&(id, NativeEvent::Focus)) {
				assert!(Instant::now() < end, "{:?}", heard.borrow());
				gtk::glib::MainContext::default().iteration(false);
			}
		};

		control::<gtk::Button>(surface.backend(), account).grab_focus();
		until_focus_is_on(account);
		surface.set_root(&tree(true));
		until_focus_is_on(item);
		surface.set_root(&tree(false));
		until_focus_is_on(account);

		window.destroy();
	}

	/// What a screen reader is told instead, when `property` of `widget` is
	/// not `text`.
	#[allow(unsafe_code)]
	fn unlike(
		widget: &impl IsA<gtk::Accessible>,
		property: gtk::ffi::GtkAccessibleProperty,
		text: &str,
	) -> Option<gtk::glib::GString> {
		let text: Stash<'_, *const std::ffi::c_char, str> = text.to_glib_none();
		let end = std::ptr::null::<std::ffi::c_char>();
		// SAFETY: These properties take one string, and GTK hands over the one
		// it returns.
		unsafe {
			from_glib_full(gtk::ffi::gtk_test_accessible_check_property(
				widget.as_ref().to_glib_none().0,
				property,
				text.0,
				end,
			))
		}
	}

	/// The widgets screen readers meet for the children of `root`.
	fn spoken_children(surface: &NativeSurface<GtkBackend>) -> Vec<gtk::Widget> {
		let root = surface.root().expect("the tree has a root");
		let state = surface.backend().state.borrow();
		surface
			.children(root)
			.iter()
			.map(|id| super::spoken(&state.widgets[id]))
			.collect()
	}

	fn surface(tree: &Element) -> NativeSurface<GtkBackend> {
		let mut surface = NativeSurface::new(GtkBackend::new());
		surface.set_viewport(300.0, 300.0);
		surface.set_root(tree);
		surface
	}

	fn a_dialog_reads_its_title_when_it_opens() {
		let dialog = |open: bool| {
			Modal(open)
				.aria_labelled_by(["title"])
				.child(Text("Discard the draft?").id("title"))
		};
		let surface = surface(&View().child(dialog(true)).child(AlertDialog(
			"delete",
			"Delete the account?",
			"This cannot be undone.",
			"Delete",
			"Keep",
			true,
			|| (),
			|| (),
		)));
		let [dialog, alert] = &spoken_children(&surface)[..] else {
			panic!("the root has two children");
		};

		assert_eq!(dialog.accessible_role(), gtk::AccessibleRole::Dialog);
		assert_eq!(unlike(dialog, LABEL, "Discard the draft?"), None);
		assert_eq!(alert.accessible_role(), gtk::AccessibleRole::AlertDialog);
		assert_eq!(unlike(alert, LABEL, "Delete the account?"), None);
		assert_eq!(unlike(alert, DESCRIPTION, "This cannot be undone."), None);
		assert_eq!(
			alert
				.downcast_ref::<gtk::Window>()
				.and_then(gtk::Window::title)
				.as_deref(),
			Some("Delete the account?")
		);
	}

	fn a_text_area_has_its_name_where_the_text_is() {
		let surface = surface(
			&View().child(
				TextArea()
					.aria_label("Notes")
					.aria_description("For the driver"),
			),
		);
		let area = &spoken_children(&surface)[0];

		assert!(area.is::<gtk::TextView>());
		assert_eq!(unlike(area, LABEL, "Notes"), None);
		assert_eq!(unlike(area, DESCRIPTION, "For the driver"), None);
	}

	fn a_half_ticked_box_reads_as_neither() {
		let tree =
			|mixed: bool| View().child(Checkbox(false).aria_label("All").indeterminate(mixed));
		let mut surface = surface(&tree(true));
		let tick = spoken_children(&surface)[0]
			.clone()
			.downcast::<gtk::CheckButton>()
			.expect("a checkbox is a check button");

		assert!(tick.is_inconsistent());
		surface.set_root(&tree(false));
		assert!(!tick.is_inconsistent());
	}

	fn a_button_says_that_it_is_pressed() {
		let surface = surface(
			&View()
				.child(Button("Bold").aria_pressed(true))
				.child(Button("Save")),
		);
		let [bold, save] = &spoken_children(&surface)[..] else {
			panic!("the root has two children");
		};

		assert_eq!(save.accessible_role(), gtk::AccessibleRole::Button);

		if (gtk::major_version(), gtk::minor_version()) >= (4, 10) {
			assert_eq!(bold.accessible_role(), crate::accessibility::TOGGLE_BUTTON);
		}
	}

	fn a_slider_and_a_radio_leave_the_words_to_the_app() {
		let volume = SliderState::new(0.0, 100.0, 40.0, None).expect("a valid range");
		let seat = RadioGroup::new("seat").expect("a valid name");
		let surface = surface(
			&View()
				.child(Slider(volume).aria_label("Volume"))
				.child(Radio(seat.clone(), true).aria_description("Costs more"))
				.child(Radio(seat, false)),
		);
		let [volume, first, second] = &spoken_children(&surface)[..] else {
			panic!("the root has three children");
		};

		assert_eq!(unlike(volume, VALUE_TEXT, "40"), None);
		assert_eq!(unlike(first, DESCRIPTION, "Costs more"), None);
		assert_eq!(unlike(second, DESCRIPTION, "Option 2 of 2"), None);
	}

	fn a_select_proposes_only_what_a_person_chooses() {
		let country = |value: &str| {
			View().child(
				Select()
					.aria_label("Country")
					.placeholder("Pick one")
					.value(value)
					.option_item(SelectOption::new("no", "Norway").group("Europe"))
					.option_item(SelectOption::new("ng", "Nigeria").group("Africa"))
					.option_item(
						SelectOption::new("aq", "Antarctica")
							.group("Africa")
							.disabled(true),
					),
			)
		};
		let mut surface = surface(&country(""));
		let heard = Rc::new(RefCell::new(Vec::new()));
		let listener = Rc::clone(&heard);
		surface
			.backend()
			.set_event_listener(move |_, event| listener.borrow_mut().push(event));
		let select = spoken_children(&surface)[0]
			.clone()
			.downcast::<gtk::DropDown>()
			.expect("a select is a drop-down");
		let shown = || crate::select::shown(&select);
		let lines = || select.model().map(|lines| lines.n_items());
		let nigeria = NativeEvent::Change { value: "ng".into() };

		assert_eq!(unlike(&select, LABEL, "Country"), None);
		assert_eq!(unlike(&select, DESCRIPTION, "Pick one"), None);
		assert_eq!(shown(), "Pick one");
		assert_eq!(lines(), Some(6), "a placeholder, two groups, three options");

		// The app has not taken the choice yet, so its own still shows.
		select.set_selected(4);
		assert_eq!(*heard.borrow(), slice::from_ref(&nigeria));
		assert_eq!(shown(), "Pick one");

		surface.set_root(&country("ng"));
		assert_eq!(shown(), "Nigeria");
		assert_eq!(unlike(&select, DESCRIPTION, "Nigeria"), None);
		assert_eq!(lines(), Some(5));

		// Neither a group nor an option that is off is a choice.
		select.set_selected(0);
		select.set_selected(4);
		assert_eq!(*heard.borrow(), [nigeria]);
	}

	fn a_color_picker_shows_the_apps_color() {
		let tree =
			|value: &str| View().child(ColorPicker().aria_label("Ink").value(value.to_owned()));
		let mut surface = surface(&tree("#2563eb"));
		let heard = Rc::new(RefCell::new(Vec::new()));
		let listener = Rc::clone(&heard);
		surface
			.backend()
			.set_event_listener(move |_, event| listener.borrow_mut().push(event));
		let button = spoken_children(&surface)[0].clone();
		let color = button
			.parent()
			.and_downcast::<gtk::ColorButton>()
			.expect("a color picker is a color button");

		assert_eq!(crate::color::hex(&color), "#2563eb");
		assert_eq!(color.title(), "Ink");
		assert_eq!(unlike(&button, LABEL, "Ink"), None);
		assert_eq!(unlike(&button, DESCRIPTION, "#2563eb"), None);

		// The app has not taken the color yet, so its own comes back.
		color.set_rgba(&gtk::gdk::RGBA::new(1.0, 0.0, 0.0, 1.0));
		color.emit_by_name::<()>("color-set", &[]);
		let red = NativeEvent::Change {
			value: "#ff0000".into(),
		};
		assert_eq!(*heard.borrow(), [red]);
		assert_eq!(crate::color::hex(&color), "#2563eb");

		surface.set_root(&tree("not a color"));
		assert_eq!(crate::color::hex(&color), "#000000");
	}

	fn an_empty_text_area_shows_its_placeholder() {
		let mut yoga = Yoga::new();
		let [root, area] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let props = TextArea()
			.placeholder("Notes")
			.color(Color(0xff00_00ff))
			.props;
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(area, NativeKind::TextArea, props),
				Mutation::InsertChild {
					parent: root,
					child: area,
					index: 0,
				},
				layout(root, 0.0, 200.0),
				layout(area, 0.0, 80.0),
			],
		);
		let window = backend
			.open_window(root, "Hint", 200, 200)
			.expect("the root has a frame");
		let frame = backend.view(area).expect("the field has a frame");
		let buffer = control::<gtk::TextView>(&backend, area).buffer();
		// Only the placeholder is in this faded color.
		let shows = |hint: bool| {
			let main = gtk::glib::MainContext::default();
			let end = Instant::now() + Duration::from_secs(5);

			while drawn(&frame).is_none_or(|node| {
				String::from_utf8_lossy(&node.serialize()).contains("rgba(255,0,0,0.6") != hint
			}) {
				assert!(Instant::now() < end, "the placeholder shows: {hint}");
				main.iteration(false);
			}
		};

		shows(true);
		buffer.set_text("Milk");
		shows(false);
		buffer.set_text("");
		shows(true);

		window.destroy();
	}

	/// A widget fills its element's box, padding included, so it is what
	/// keeps its text away from the edges.
	fn text_keeps_the_space_around_it() {
		let mut yoga = Yoga::new();
		let [root, label, line, area] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let padded = |text: &str| {
			let mut props = NativeProps {
				text: Some(text.into()),
				background: Some(Color(0xffff_ffff)),
				..NativeProps::default()
			};
			props.content_insets = Some(Rect {
				top: 12.0,
				right: 40.0,
				bottom: 4.0,
				left: 24.0,
			});
			props
		};
		let insert = |child, index| Mutation::InsertChild {
			parent: root,
			child,
			index,
		};
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(
					label,
					NativeKind::Text,
					NativeProps {
						background: None,
						..padded("Name")
					},
				),
				create(line, NativeKind::TextInput, padded("")),
				create(area, NativeKind::TextArea, padded("")),
				insert(label, 0),
				insert(line, 1),
				insert(area, 2),
				layout(root, 0.0, 200.0),
				layout(label, 0.0, 40.0),
				layout(line, 40.0, 40.0),
				layout(area, 80.0, 80.0),
			],
		);
		let window = backend
			.open_window(root, "Padding", 200, 200)
			.expect("the root has a frame");
		let entry = control::<gtk::Text>(&backend, line);
		let view = control::<gtk::TextView>(&backend, area);
		let main = gtk::glib::MainContext::default();

		while entry.width() == 0 {
			main.iteration(true);
		}

		let start = entry
			.compute_point(
				&backend.view(line).expect("the field has a frame"),
				&gtk::graphene::Point::zero(),
			)
			.expect("the text is inside the field");
		assert_eq!((start.x(), entry.width()), (24.0, 200 - 24 - 40));
		assert_eq!(
			[
				view.top_margin(),
				view.right_margin(),
				view.bottom_margin(),
				view.left_margin(),
			],
			[12, 40, 4, 24]
		);
		let drawn = drawn(&backend.view(label).expect("the label has a frame"))
			.expect("the label draws")
			.bounds();
		assert!(
			(24.0..26.0).contains(&drawn.x()) && (12.0..18.0).contains(&drawn.y()),
			"{drawn:?}"
		);

		window.destroy();
	}

	/// What a widget drew last.
	fn drawn(widget: &gtk::Widget) -> Option<gtk::gsk::RenderNode> {
		let paintable = gtk::WidgetPaintable::new(Some(widget));
		let snapshot = gtk::Snapshot::new();
		paintable.snapshot(
			&snapshot,
			f64::from(widget.width()),
			f64::from(widget.height()),
		);
		snapshot.to_node()
	}

	fn a_spinner_reads_as_progress_unless_it_has_a_role() {
		let mut yoga = Yoga::new();
		let [root, plain, status] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let indicator = ActivityIndicator(true).aria_label("Loading");
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(
					plain,
					NativeKind::ActivityIndicator,
					indicator.clone().props,
				),
				create(
					status,
					NativeKind::ActivityIndicator,
					indicator.role(Role::Status).props,
				),
			],
		);
		let role = |id| control::<gtk::Spinner>(&backend, id).accessible_role();

		assert_eq!(role(plain), gtk::AccessibleRole::ProgressBar);
		assert_eq!(role(status), gtk::AccessibleRole::Status);
	}

	/// 96 dots an inch is the standard size, and "Large Text" is 1.25 of it.
	fn the_text_size_follows_the_font_resolution() {
		let settings = gtk::Settings::default().unwrap();
		let shown = [96.0, 120.0, -1.0_f32 / 1024.0].map(|dots| {
			settings.set_gtk_xft_dpi((dots * 1024.0) as i32);
			crate::text_scale(&settings).factor()
		});
		settings.reset_property("gtk-xft-dpi");
		assert_eq!(shown, [1.0, 1.25, 1.0]);
	}

	/// The app hears each letter without giving the field a text, so the
	/// letters stay when something else about it changes, and go when the app
	/// takes its own text away.
	fn a_field_without_a_text_keeps_what_the_person_typed() {
		let mut yoga = Yoga::new();
		let [root, line, area] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let insert = |child, index| Mutation::InsertChild {
			parent: root,
			child,
			index,
		};
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(line, NativeKind::TextInput, NativeProps::default()),
				create(area, NativeKind::TextArea, NativeProps::default()),
				insert(line, 0),
				insert(area, 1),
				layout(root, 0.0, 200.0),
				layout(line, 0.0, 40.0),
				layout(area, 60.0, 80.0),
			],
		);
		let window = backend
			.open_window(root, "Fields", 200, 200)
			.expect("the root has a frame");
		let entry = control::<gtk::Entry>(&backend, line);
		let buffer = control::<gtk::TextView>(&backend, area).buffer();
		let shown = || {
			let (start, end) = buffer.bounds();
			(
				entry.text().to_string(),
				buffer.text(&start, &end, false).to_string(),
			)
		};
		let update = |backend: &mut GtkBackend, props: &NativeProps| {
			for id in [line, area] {
				batch(
					backend,
					[Mutation::UpdateProps {
						id,
						props: Box::new(props.clone()),
					}],
				);
			}
		};

		entry.set_text("hi");
		buffer.set_text("hi");
		assert_eq!(shown(), ("hi".to_owned(), "hi".to_owned()));

		let mut props = TextInput().placeholder("Name").props;
		update(&mut backend, &props);
		assert_eq!(shown(), ("hi".to_owned(), "hi".to_owned()));

		props.value = Some("Ada".into());
		update(&mut backend, &props);
		assert_eq!(shown(), ("Ada".to_owned(), "Ada".to_owned()));

		props.value = None;
		update(&mut backend, &props);
		assert_eq!(shown(), (String::new(), String::new()));

		window.destroy();
	}

	/// An app that groups the digits of a number writes a new text while the
	/// person is in the middle of the old one.
	fn a_field_keeps_its_caret_when_the_app_rewrites_the_text() {
		let mut yoga = Yoga::new();
		let [root, line, area] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let insert = |child, index| Mutation::InsertChild {
			parent: root,
			child,
			index,
		};
		let field = |value: &str| TextInput().value(value).props;
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(line, NativeKind::TextInput, field("1234")),
				create(area, NativeKind::TextArea, field("1234")),
				insert(line, 0),
				insert(area, 1),
				layout(root, 0.0, 200.0),
				layout(line, 0.0, 40.0),
				layout(area, 60.0, 80.0),
			],
		);
		let window = backend
			.open_window(root, "Fields", 200, 200)
			.expect("the root has a frame");
		let entry = control::<gtk::Entry>(&backend, line);
		let view = control::<gtk::TextView>(&backend, area);
		let buffer = view.buffer();
		let write = |backend: &mut GtkBackend, value: &str| {
			for id in [line, area] {
				batch(
					backend,
					[Mutation::UpdateProps {
						id,
						props: Box::new(field(value)),
					}],
				);
			}

			(entry.position(), buffer.cursor_position())
		};
		let place = |offset: i32| {
			entry.set_position(offset);
			buffer.place_cursor(&buffer.iter_at_offset(offset));
		};

		entry.grab_focus();
		place(2);
		assert_eq!(write(&mut backend, "1,234").0, 3);
		place(5);
		assert_eq!(write(&mut backend, "Bookings"), (8, 5));

		view.grab_focus();
		place(3);
		assert_eq!(write(&mut backend, "1kings"), (3, 1));

		window.destroy();
	}

	/// The control of type `W` somewhere in the node's frame.
	fn control<W: IsA<gtk::Widget>>(backend: &GtkBackend, id: NodeId) -> W {
		fn find<W: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<W> {
			if let Some(found) = widget.downcast_ref::<W>() {
				return Some(found.clone());
			}

			let mut child = widget.first_child();

			while let Some(next) = child {
				if let Some(found) = find(&next) {
					return Some(found);
				}

				child = next.next_sibling();
			}

			None
		}

		find(&backend.view(id).expect("the node has a frame")).expect("the frame holds the control")
	}

	/// A widget has a tooltip, a motion controller, and a secondary-click
	/// gesture while its props ask for them, and reports through each.
	fn a_widget_hears_the_pointer_while_its_props_ask() {
		let mut yoga = Yoga::new();
		let [root, row] = std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		let heard = Rc::new(RefCell::new(Vec::new()));
		let log = Rc::clone(&heard);
		backend.set_event_listener(move |id, event| log.borrow_mut().push((id, event)));
		let mut asks = NativeProps {
			background: Some(Color(0x00ff_00ff)),
			..NativeProps::default()
		};
		let quiet = asks.clone();
		asks.tooltip = Some("Rename".into());
		asks.tracks_hover = Some(leptoskit_native::HoverTracking::Style);
		asks.tracks_context_menu = Some(true);
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(row, NativeKind::View, asks.clone()),
				Mutation::InsertChild {
					parent: root,
					child: row,
					index: 0,
				},
				layout(root, 0.0, 200.0),
				layout(row, 20.0, 40.0),
			],
		);
		let window = backend
			.open_window(root, "Pointer", 200, 200)
			.expect("the root has a frame");
		let frame = backend.view(row).expect("the row has a frame");
		let controllers = |frame: &gtk::Widget| {
			let all = frame.observe_controllers();
			let all: Vec<_> = (0..all.n_items()).filter_map(|i| all.item(i)).collect();
			(
				all.iter()
					.find_map(|item| item.downcast_ref::<gtk::EventControllerMotion>())
					.cloned(),
				all.iter()
					.find_map(|item| item.downcast_ref::<gtk::GestureClick>())
					.cloned(),
			)
		};
		let (motion, click) = controllers(&frame);
		let motion = motion.expect("hovering is tracked");
		assert_eq!(frame.tooltip_text().as_deref(), Some("Rename"));
		assert_eq!(
			click.expect("secondary clicks are tracked").button(),
			gtk::gdk::BUTTON_SECONDARY
		);

		motion.emit_by_name::<()>("enter", &[&1.0f64, &1.0f64]);
		motion.emit_by_name::<()>("leave", &[]);
		assert_eq!(
			*heard.borrow(),
			[
				(row, NativeEvent::Hover { entered: true }),
				(row, NativeEvent::Hover { entered: false }),
			]
		);

		// Props that stop asking take everything down again.
		batch(
			&mut backend,
			[Mutation::UpdateProps {
				id: row,
				props: Box::new(quiet),
			}],
		);
		assert_eq!(frame.tooltip_text(), None);
		assert!(matches!(controllers(&frame), (None, None)));

		// A frame that still listens is never handed to another node.
		batch(
			&mut backend,
			[Mutation::UpdateProps {
				id: row,
				props: Box::new(asks),
			}],
		);
		batch(&mut backend, remove(root, row));
		let next = yoga.create_node();
		batch(
			&mut backend,
			[create(
				next,
				NativeKind::View,
				NativeProps {
					background: Some(Color(0x00ff_00ff)),
					..NativeProps::default()
				},
			)],
		);
		assert_ne!(backend.view(next), Some(frame));
		window.close();
	}

	/// The frame a deleted node left behind serves the next node of its
	/// kind, which shows nothing of what the first one set; a frame still
	/// holding a child it could not give back is not reused.
	fn a_reused_frame_keeps_nothing_of_its_last_node() {
		let mut yoga = Yoga::new();
		let [root, card, first, second, button, other] =
			std::array::from_fn(|_| yoga.create_node());
		let mut backend = GtkBackend::new();
		// The card draws, so it keeps a view of its own: a view that only
		// arranges its children has none.
		let card_props = NativeProps {
			background: Some(Color(0x00ff_00ff)),
			..NativeProps::default()
		};
		let mut styled = NativeProps {
			text: Some("First".into()),
			hidden: Some(true),
			enabled: Some(false),
			corner_radius: Some(4.0),
			background: Some(Color(0xff00_00ff)),
			..NativeProps::default()
		};
		styled.opacity = Some(0.5);
		batch(
			&mut backend,
			[
				create(root, NativeKind::View, NativeProps::default()),
				create(card, NativeKind::View, card_props.clone()),
				create(first, NativeKind::Text, styled),
				Mutation::InsertChild {
					parent: root,
					child: card,
					index: 0,
				},
				Mutation::InsertChild {
					parent: card,
					child: first,
					index: 0,
				},
			],
		);
		let card_frame = backend.view(card).expect("the card has a frame");
		let text_frame = backend.view(first).expect("the text has a frame");

		// The card and its text come down together, children first.
		let mut down = remove(card, first).to_vec();
		down.extend(remove(root, card));
		batch(&mut backend, down);
		assert!(text_frame.parent().is_none(), "a kept frame is in no tree");
		assert!(card_frame.first_child().is_none(), "a kept view is empty");

		batch(
			&mut backend,
			[
				create(card, NativeKind::View, card_props.clone()),
				create(
					second,
					NativeKind::Text,
					NativeProps {
						text: Some("Second".into()),
						..NativeProps::default()
					},
				),
				Mutation::InsertChild {
					parent: root,
					child: card,
					index: 0,
				},
				Mutation::InsertChild {
					parent: card,
					child: second,
					index: 0,
				},
			],
		);
		assert_eq!(backend.view(card), Some(card_frame.clone()));
		let reused = backend.view(second).expect("the second text has a frame");
		assert_eq!(
			reused, text_frame,
			"the second text reuses the first one's frame"
		);
		assert_eq!(reused.parent(), Some(card_frame.clone()));
		assert!((reused.opacity() - 1.0).abs() < f64::EPSILON);
		assert!(reused.is_visible());
		assert!(reused.is_sensitive());

		assert!(
			!reused
				.css_classes()
				.iter()
				.any(|class| class.starts_with("leptoskit-corner")),
			"the first text's corners went with it"
		);
		let frame = reused
			.downcast_ref::<Frame>()
			.expect("a text frame is a frame");
		assert_eq!(frame.props().text.as_deref(), Some("Second"));
		assert_eq!(frame.props().background, None);

		// A button's frame is not kept, so the card holding it is not either.
		batch(
			&mut backend,
			[
				create(button, NativeKind::Button, NativeProps::default()),
				Mutation::InsertChild {
					parent: card,
					child: button,
					index: 1,
				},
			],
		);
		let mut down = remove(card, second).to_vec();
		down.extend(remove(card, button));
		down.extend(remove(root, card));
		batch(&mut backend, down);
		batch(
			&mut backend,
			[create(other, NativeKind::View, NativeProps::default())],
		);
		assert_ne!(backend.view(other), Some(card_frame));
	}

	fn layout(id: NodeId, y: f32, height: f32) -> Mutation {
		Mutation::UpdateLayout {
			id,
			x: 0.0,
			y,
			width: 200.0,
			height,
		}
	}

	/// The color of row `index` of the scrolled list.
	fn row_color(index: usize) -> Color {
		Color(0x2040_00ff | ((index as u32 * 6) << 24))
	}

	/// Runs GTK until `window` paints again, then renders `root`'s pixels.
	fn painted(backend: &GtkBackend, window: &gtk::Window, root: NodeId) -> gtk::gdk::Texture {
		let clock = window
			.frame_clock()
			.expect("a shown window has a frame clock");
		let painted = Rc::new(std::cell::Cell::new(false));
		let handler = clock.connect_after_paint({
			let painted = painted.clone();
			move |_| painted.set(true)
		});
		clock.request_phase(gtk::gdk::FrameClockPhase::AFTER_PAINT);
		let context = gtk::glib::MainContext::default();
		let deadline = Instant::now() + Duration::from_secs(10);

		while !painted.get() {
			assert!(
				Instant::now() < deadline,
				"the window paints within ten seconds"
			);
			context.iteration(false);
		}

		clock.disconnect(handler);
		let png = backend.snapshot_png(root).expect("the root renders");
		gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(png)).expect("a PNG")
	}

	/// The pixel at (`x`, `y`) of `texture`, as `0xRRGGBBAA`.
	fn pixel(texture: &gtk::gdk::Texture, x: usize, y: usize) -> u32 {
		let width = texture.width() as usize;
		let mut data = vec![0; width * texture.height() as usize * 4];
		texture.download(&mut data, width * 4);
		// Downloaded as premultiplied BGRA in native byte order.
		let at = (y * width + x) * 4;
		u32::from_be_bytes([data[at + 2], data[at + 1], data[at], data[at + 3]])
	}

	/// The app's text color goes with the app's page. Drawn on a fill the
	/// theme picked for its own text, white text on a dark page was white on
	/// white, and selected text was dark on dark.
	fn plain_controls_can_be_read_on_the_apps_page() {
		let kinds = [
			NativeKind::TextInput,
			NativeKind::TextArea,
			NativeKind::Button,
		];
		let settings = gtk::Settings::default().expect("a display has settings");
		let themed_dark = settings.is_gtk_application_prefer_dark_theme();

		// Each page is the opposite of the theme.
		for dark_theme in [false, true] {
			settings.set_gtk_application_prefer_dark_theme(dark_theme);
			let (page, ink) = if dark_theme {
				(Color(0xffff_ffff), Color(0x0000_00ff))
			} else {
				(Color(0x0000_00ff), Color(0xffff_ffff))
			};
			let mut yoga = Yoga::new();
			let root = yoga.create_node();
			let controls = kinds.map(|_| yoga.create_node());
			let mut backend = GtkBackend::new();
			let mut mutations = vec![create(
				root,
				NativeKind::View,
				NativeProps {
					background: Some(page),
					..NativeProps::default()
				},
			)];

			for (index, (control, kind)) in controls.into_iter().zip(kinds).enumerate() {
				mutations.push(create(
					control,
					kind,
					NativeProps {
						text: Some("MMMMMM".into()),
						color: Some(ink),
						..NativeProps::default()
					},
				));
				mutations.push(Mutation::InsertChild {
					parent: root,
					child: control,
					index,
				});
				mutations.push(layout(control, 40.0 * index as f32, 40.0));
			}

			mutations.push(layout(root, 0.0, 120.0));
			batch(&mut backend, mutations);
			let window = backend
				.open_window(root, "readable", 200, 120)
				.expect("the page opens");
			window.present();
			let entry = backend
				.control(controls[0])
				.and_downcast::<gtk::Entry>()
				.expect("a text field is an entry");
			entry.grab_focus();
			entry.select_region(0, -1);
			let page = backend.view(root).expect("the page has a frame");
			let main = gtk::glib::MainContext::default();
			let end = Instant::now() + Duration::from_secs(5);

			while drawn(&page).is_none() {
				assert!(Instant::now() < end, "the page draws");
				main.iteration(false);
			}

			let texture = painted(&backend, &window, root);
			// How bright a pixel is, from 0 to 255.
			let light = |x: usize, y: usize| {
				let [red, green, blue, _] = pixel(&texture, x, y).to_be_bytes();
				(u32::from(red) + u32::from(green) + u32::from(blue)) / 3
			};

			for (index, kind) in kinds.into_iter().enumerate() {
				let top = 40 * index;
				// Inside the border, right of the text and above its line.
				let fill = light(190, top + 6);
				let text = (0..40)
					.flat_map(|y| (0..200).map(move |x| (x, y)))
					.filter(|(x, y)| (6..194).contains(x) && (6..34).contains(y))
					.map(|(x, y)| light(x, top + y).abs_diff(fill))
					.max()
					.expect("the control has pixels");

				assert!(
					fill.abs_diff(light(199, 119)) < 60,
					"the page shows through {kind:?}, dark theme: {dark_theme}"
				);
				assert!(
					text > 170,
					"the text of {kind:?} stands out by {text}, dark theme: {dark_theme}"
				);
			}

			window.close();
		}

		settings.set_gtk_application_prefer_dark_theme(themed_dark);
	}

	/// A scroll view's content draws only the rows near what it shows, and
	/// draws again when it scrolls, so a row scrolled into view is never
	/// blank.
	fn a_scrolled_list_draws_the_rows_it_shows() {
		const ROWS: usize = 40;
		let mut yoga = Yoga::new();
		let scroll = yoga.create_node();
		let column = yoga.create_node();
		let rows: Vec<NodeId> = (0..ROWS).map(|_| yoga.create_node()).collect();
		let mut backend = GtkBackend::new();
		let mut mutations = vec![
			create(scroll, NativeKind::ScrollView, NativeProps::default()),
			create(column, NativeKind::View, NativeProps::default()),
			Mutation::InsertChild {
				parent: scroll,
				child: column,
				index: 0,
			},
			layout(scroll, 0.0, 100.0),
			layout(column, 0.0, 50.0 * ROWS as f32),
		];

		for (index, row) in rows.iter().enumerate() {
			mutations.push(create(
				*row,
				NativeKind::View,
				NativeProps {
					background: Some(row_color(index)),
					..NativeProps::default()
				},
			));
			mutations.push(Mutation::InsertChild {
				parent: column,
				child: *row,
				index,
			});
			mutations.push(layout(*row, 50.0 * index as f32, 50.0));
		}

		batch(&mut backend, mutations);
		let window = backend
			.open_window(scroll, "scroll", 200, 100)
			.expect("the scroll view opens");
		window.present();
		let texture = painted(&backend, &window, scroll);
		assert_eq!(pixel(&texture, 100, 25), row_color(0).0);

		let adjustment = backend
			.control(scroll)
			.and_downcast::<gtk::ScrolledWindow>()
			.expect("a scroll view is a scrolled window")
			.vadjustment();

		// The last two rows fill the last page.
		for row in [20, 38, 7] {
			adjustment.set_value(50.0 * row as f64);
			let texture = painted(&backend, &window, scroll);
			assert_eq!(
				pixel(&texture, 100, 25),
				row_color(row).0,
				"row {row} shows once scrolled to"
			);
		}

		window.destroy();
	}

	/// An animated offset carries the content there over several frames, as
	/// on the other platforms, rather than in one.
	#[expect(
		clippy::field_reassign_with_default,
		reason = "the offset is a rare prop, which a struct literal cannot name"
	)]
	fn an_animated_scroll_moves_over_several_frames() {
		let mut yoga = Yoga::new();
		let scroll = yoga.create_node();
		let column = yoga.create_node();
		let mut backend = GtkBackend::new();
		batch(
			&mut backend,
			[
				create(scroll, NativeKind::ScrollView, NativeProps::default()),
				create(column, NativeKind::View, NativeProps::default()),
				Mutation::InsertChild {
					parent: scroll,
					child: column,
					index: 0,
				},
				layout(scroll, 0.0, 100.0),
				layout(column, 0.0, 2_000.0),
			],
		);
		let window = backend
			.open_window(scroll, "scroll", 200, 100)
			.expect("the scroll view opens");
		window.present();
		let scrolled = backend
			.control(scroll)
			.and_downcast::<gtk::ScrolledWindow>()
			.expect("a scroll view is a scrolled window");
		let adjustment = scrolled.vadjustment();

		let context = gtk::glib::MainContext::default();
		let deadline = Instant::now() + Duration::from_secs(10);

		// A scroll view off screen has no frames to animate over.
		while !scrolled.is_mapped() {
			assert!(Instant::now() < deadline, "the scroll view shows");
			context.iteration(false);
		}

		let mut props = NativeProps::default();
		props.scroll_offset = Some(leptoskit_native::ScrollOffset::new(0.0, 1_000.0).animated());
		batch(
			&mut backend,
			[Mutation::UpdateProps {
				id: scroll,
				props: Box::new(props),
			}],
		);
		assert!(
			adjustment.value() < 1.0,
			"an animated scroll starts where it was"
		);

		let mut between = false;

		while (adjustment.value() - 1_000.0).abs() > 0.5 {
			assert!(
				Instant::now() < deadline,
				"the scroll stopped at {}",
				adjustment.value()
			);
			context.iteration(false);
			between |= adjustment.value() > 1.0 && adjustment.value() < 999.0;
			std::thread::sleep(Duration::from_millis(1));
		}

		assert!(between, "the scroll showed no offset between its ends");
		window.destroy();
	}
}
