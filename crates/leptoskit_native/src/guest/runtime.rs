#![allow(unsafe_code)]

use std::cell::Cell;
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

use futures::executor::LocalPool;
use futures::executor::LocalSpawner;
use futures::task::LocalSpawnExt;

use super::tree::Host;
use super::tree::Tree;
use super::tree::decode_event;
use super::tree::invoke;
use crate::Element;
use crate::EventOutcome;
use crate::remember::ScreenState;

#[link(wasm_import_module = "leptoskit")]
unsafe extern "C" {
	fn node_create(id: i64, kind: i32);
	fn node_set_props(id: i64, pointer: *const u8, length: usize);
	fn node_insert(parent: i64, child: i64, index: i32);
	fn node_delete(id: i64);
	fn commit();
}

struct Application {
	view: Rc<dyn Fn() -> Element>,
	/// What [`remember`](crate::remember::remember) keeps between builds.
	state: ScreenState,
	tree: Tree,
	/// The view read a signal while it was built, outside a binding. The next
	/// write of that signal rebuilds the view; a write it did not read does
	/// not.
	root_tracked: bool,
}

thread_local! {
	static APPLICATION: RefCell<Option<Application>> = const { RefCell::new(None) };
	/// Tasks the guest runs for the application. The spawner is kept apart from
	/// the pool, so a task that spawns another while the pool runs it does not
	/// borrow the pool again.
	static POOL: RefCell<LocalPool> = RefCell::new(LocalPool::new());
	static SPAWNER: LocalSpawner = POOL.with(|pool| pool.borrow().spawner());
	/// The reactive owner every application signal belongs to.
	static OWNER: RefCell<Option<leptoskit_reactive::Owner>> = const { RefCell::new(None) };
	static PAYLOAD: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
	/// What the outermost [`commit_once`] still has to commit, while one runs.
	static COMMIT: Cell<Commit> = const { Cell::new(Commit::Now) };
	/// What the turn the guest is running has asked of the view.
	static TURN: Cell<Turn> = const { Cell::new(Turn::CLOSED) };
	/// The runtime is changing the tree, which nothing else can read then.
	static CHANGING: Cell<bool> = const { Cell::new(false) };
	/// What the tree's own content asked for while it was changing.
	static LATER: Cell<Later> = const { Cell::new(Later::NOTHING) };
	/// The event being handled said it changed nothing the view shows.
	static UNCHANGED: Cell<bool> = const { Cell::new(false) };
	static VIEWPORT: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
	/// The appearance the last rendered root carried to the host.
	static SENT_APPEARANCE: Cell<Option<crate::Appearance>> =
		const { Cell::new(None) };
}

/// When the host hears that the tree changed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Commit {
	/// At once: no [`commit_once`] is running.
	Now,
	/// Nothing changed yet inside the one running.
	Held,
	/// Once the one running ends.
	Due,
}

/// Commits what `change` did to the tree once, at its end.
///
/// A list or a condition that changed is a commit of its own, and so are the
/// view and its bindings. The host shows only the last commit of a call into
/// the guest, but assembles the whole tree for each one after the first. A
/// large screen with many lists went past the host's limit that way.
fn commit_once(change: impl FnOnce()) {
	if COMMIT.get() != Commit::Now {
		change();
		return;
	}

	COMMIT.set(Commit::Held);
	change();

	if COMMIT.replace(Commit::Now) == Commit::Due {
		Imports.commit();
	}
}

/// A turn the runtime settles once, at its end: the handlers of one event,
/// or the tasks one poll runs.
///
/// A turn that starts inside another, such as a poll a handler's
/// [`spawn`] runs, joins it, so the view is built at most once for both.
#[derive(Clone, Copy)]
struct Turn {
	open: bool,
	/// The application called [`render`].
	render: bool,
	/// A handled event may have changed state the view keeps in plain values.
	event: bool,
}

impl Turn {
	const CLOSED: Self = Self {
		open: false,
		render: false,
		event: false,
	};

	/// Opens a turn, or joins the one already open. Returns whether this call
	/// opened it, and so must close it.
	fn open() -> bool {
		let turn = TURN.get();

		if turn.open {
			return false;
		}

		TURN.set(Self {
			open: true,
			..Self::CLOSED
		});
		true
	}

	/// Closes the turn and settles what it wrote, rendering once if anything
	/// in it asked.
	fn close() {
		let turn = TURN.replace(Self::CLOSED);
		commit_once(|| sync(turn.event, turn.render));
	}

	fn update(change: impl FnOnce(&mut Self)) {
		let mut turn = TURN.get();
		change(&mut turn);
		TURN.set(turn);
	}
}

/// What waits until the tree has changed.
///
/// A region builds its content while the runtime changes the tree, and that
/// content may [`spawn`] the task that fetches what it shows, or ask for a
/// [`render`]. Either would read the tree again.
#[derive(Clone, Copy)]
struct Later {
	poll: bool,
	render: bool,
}

impl Later {
	const NOTHING: Self = Self {
		poll: false,
		render: false,
	};

	fn ask(change: impl FnOnce(&mut Self)) {
		let mut later = LATER.get();
		change(&mut later);
		LATER.set(later);
	}

	/// Does what was asked, now that the tree can be read again. The tasks run
	/// first, so the view is built once, with what they wrote.
	fn catch_up() {
		let later = LATER.replace(Self::NOTHING);

		if !later.poll && !later.render {
			return;
		}

		let opened = Turn::open();

		if later.poll {
			poll();
		}

		if later.render {
			render();
		}

		if opened {
			Turn::close();
		}
	}
}

/// Changes the mounted tree. Follow it with [`Later::catch_up`].
fn change_tree(change: impl FnOnce(&mut Application)) {
	APPLICATION.with_borrow_mut(|application| {
		if let Some(application) = application.as_mut() {
			CHANGING.set(true);
			change(application);
			CHANGING.set(false);
		}
	});
}

/// The host's viewport, `(width, height)` in layout units, once the host has
/// reported it.
///
/// Layout and responsive classes already follow the viewport on the host;
/// read this when the application itself decides by size, such as how many
/// rows a list shows.
pub fn viewport() -> Option<(f32, f32)> {
	VIEWPORT.get()
}

/// Records the host's viewport and renders again.
///
/// Forward the optional `leptoskit_viewport(width: f32, height: f32)` export
/// here. Hosts call it before `leptoskit_main` and whenever the viewport
/// changes; hosts that predate it never call it, and [`viewport`] stays
/// `None`.
pub fn set_viewport(width: f32, height: f32) {
	if width.is_finite() && height.is_finite() {
		VIEWPORT.set(Some((width.max(0.0), height.max(0.0))));
		render();
	}
}

/// Mounts a portable application tree in the native Wasm host.
///
/// Create application state before this call and capture it in `view`. The
/// closure runs again when it read a signal that has since changed; a write
/// that only reaches a binding, [`For`](crate::reactive::For), or
/// [`Show`](crate::reactive::Show) updates those and does not run it. State
/// a screen keeps for itself comes from
/// [`remember`](crate::remember::remember), which hands each build the
/// values the last one left. The application must export the ABI entry
/// points that forward to this module.
///
/// # Panics
/// Panics for an invalid control tree, unsupported custom widget, or a tree
/// deeper than the native ABI's 256-level limit.
pub fn mount(view: impl Fn() -> Element + 'static) {
	ensure_owner();
	let state = ScreenState::new();
	state.provide();
	APPLICATION.with_borrow_mut(|application| {
		let tree = application
			.take()
			.map_or_else(Tree::default, |app| app.tree);
		*application = Some(Application {
			view: Rc::new(view),
			state,
			tree,
			root_tracked: false,
		});
	});
	render();
}

/// Binds application signals to the renderer for this thread.
///
/// Signals need an owner to belong to and to be disposed with. The application
/// lives as long as the guest does, so one owner is created on first mount and
/// left current: a signal created in an event handler, a scenario, or a render
/// then lives for the application's lifetime.
struct GuestExecutor;

impl leptoskit_reactive::LocalCustomExecutor for GuestExecutor {
	fn spawn_local(&self, fut: leptoskit_reactive::PinnedLocalFuture<()>) {
		let _ = SPAWNER.try_with(|spawner| spawner.spawn_local(fut));
	}
}

fn ensure_owner() {
	super::panic::install();
	OWNER.with_borrow_mut(|owner| {
		if owner.is_none() {
			let created = leptoskit_reactive::Owner::new();
			created.set();
			*owner = Some(created);
			SPAWNER.with(|_| ());
			// Install the runtime's pool only as a fallback: a guest that
			// already installed its own local executor (such as a scaffold's
			// `tasks::start()`) polls that pool instead of `guest::poll()`.
			let _ = leptoskit_reactive::Executor::try_init_local_custom_executor(GuestExecutor);
		}
	});
}

/// Settles whatever a turn wrote, without the application asking.
///
/// The native host calls this after every turn it gives the guest — the
/// plugin poll that runs application tasks, and the module's own start —
/// through the `leptoskit_flush` export. [`For`](crate::reactive::For) and
/// [`Show`](crate::reactive::Show) rebuild their own children, and bindings
/// rewrite the nodes whose value differs. The view is built again only when
/// it read the signal that changed.
pub fn flush() {
	if CHANGING.get() {
		return;
	}

	commit_once(|| sync(false, false));
}

/// Builds the view again and commits it, after state changed outside a
/// signal.
///
/// Call this after polling an application executor or receiving a plugin
/// reply. Inside an event handler, or a task [`poll`] runs, the view is built
/// once when the turn ends instead, however many times this is called, so a
/// handler that writes several values and renders after each still costs one
/// build. Layout, responsive styles, and native text measurement stay on the
/// host. The content of a region that calls this while it is built is shown
/// first, and the view is built after it. Calling it before [`mount`] has no
/// effect.
pub fn render() {
	if CHANGING.get() {
		Later::ask(|later| later.render = true);
		return;
	}

	if TURN.get().open {
		Turn::update(|turn| turn.render = true);
		return;
	}

	commit_once(|| {
		build();
		Later::catch_up();
	});
}

/// Builds the view and commits it.
fn build() {
	let mounted = APPLICATION.with_borrow(|application| {
		application
			.as_ref()
			.map(|application| (Rc::clone(&application.view), application.state.clone()))
	});

	let Some((view, state)) = mounted else {
		return;
	};

	// The tree evaluates new lists while it updates, so they are part of the
	// build too.
	state.build(|| {
		// A `memo` element the committed tree already shows from the same
		// dependencies is kept rather than built again. Lists the tree
		// evaluates while it updates are built in full.
		APPLICATION.with_borrow_mut(|application| {
			if let Some(application) = application.as_mut() {
				crate::memo::begin(application.tree.take_memos());
			}
		});
		let (mut element, tracked) = super::track::render_tracking(move || view());
		let memos = crate::memo::close();

		// The host resolves `dark:` against the appearance the root carries.
		let appearance = crate::appearance::chosen();
		element.props.appearance = appearance;
		SENT_APPEARANCE.set(appearance);

		change_tree(|application| {
			application.root_tracked = tracked;
			application.tree.restore_memos(memos);
			application.tree.update(element, &mut Imports);
		});
		crate::memo::end();
	});
}

/// Tells the runtime that the event being handled changed nothing the view
/// shows.
///
/// A view that keeps its state in plain values is built again after every
/// event it handles, since the runtime cannot see what a handler changed.
/// Call this from a handler that knows the answer, such as a scroll that
/// keeps a virtual list's window, and that build is skipped. A signal the
/// handler wrote still updates what reads it, and a call to [`render`] still
/// renders. Outside an event handler this does nothing.
pub fn unchanged() {
	UNCHANGED.set(true);
}

/// Runs queued tasks, then settles what they wrote.
///
/// The generated guest exports `leptoskit_poll` as a call to this. The host
/// calls that export after a plugin reply, so an application does not keep an
/// executor of its own. A task spawned from inside a poll is queued for the
/// poll already running, and one spawned from an event handler runs before
/// the handler's turn settles; either way the turn settles once. One spawned
/// by the content of a region runs once the region is built.
pub fn poll() {
	if CHANGING.get() {
		Later::ask(|later| later.poll = true);
		return;
	}

	let opened = Turn::open();
	// The pool is busy only while a poll runs it, and a task spawned then is
	// queued for that run.
	let _ = POOL.try_with(|pool| {
		if let Ok(mut pool) = pool.try_borrow_mut() {
			pool.run_until_stalled();
		}
	});

	if opened {
		Turn::close();
	}
}

/// Queues `task` on the guest executor and runs it until it waits, or once the
/// tree has changed when the content of a region calls this.
pub fn spawn(task: impl Future<Output = ()> + 'static) {
	SPAWNER
		.with(|spawner| spawner.spawn_local(task))
		.expect("the guest executor lives as long as the guest");
	poll();
}

/// Settles the turn. `on_event` rebuilds a view that has no bindings and no
/// regions, which is how a press that stores its state in a plain value still
/// reaches the screen. A flush never does that: nothing reactive asked.
/// `asked` rebuilds any view: the application called [`render`].
fn sync(on_event: bool, asked: bool) {
	let dirty = super::track::take_root_dirty();
	let (tracked, dynamic) = APPLICATION.with_borrow(|application| {
		application.as_ref().map_or((false, false), |application| {
			(application.root_tracked, application.tree.has_dynamic())
		})
	});

	let kind = if tracked {
		super::track::ViewKind::Tracked { dirty }
	} else if dynamic {
		super::track::ViewKind::Dynamic
	} else {
		super::track::ViewKind::Plain
	};

	// A new appearance reaches the host on the root, so the turn that chose
	// it renders even when nothing else asked to.
	if asked
		|| super::track::needs_render(kind, on_event)
		|| crate::appearance::chosen() != SENT_APPEARANCE.get()
	{
		build();
	}

	change_tree(|application| application.tree.settle(&mut Imports));
	Later::catch_up();
}

/// Allocates the initialized buffer used by the host for one payload event.
///
/// Forward the native ABI's `leptoskit_alloc` export here. The returned pointer
/// stays valid until the next call to [`alloc`] or [`dispatch`]. Allocation
/// failure returns zero; [`dispatch`] releases the buffer after consuming it.
pub fn alloc(length: i32) -> i32 {
	PAYLOAD.with_borrow_mut(|payload| {
		let mut next = Vec::new();

		if next.try_reserve_exact(length as u32 as usize).is_err() {
			return 0;
		}

		next.resize(length as u32 as usize, 0);
		let pointer = next.as_mut_ptr() as i32;
		*payload = next;
		pointer
	})
}

/// Dispatches one native ABI event, then settles what the handler wrote.
///
/// Forward `leptoskit_event` here. Payload pointers must identify the complete
/// buffer returned by [`alloc`]; arbitrary guest pointers are rejected without
/// dereferencing them. Returns one when a handler consumes the event, zero for
/// an unknown target, unsupported event, invalid payload, or unhandled event.
pub fn dispatch(node: i64, kind: i32, pointer: i32, length: i32) -> i32 {
	let mut payload = PAYLOAD.with_borrow_mut(std::mem::take);

	if length == 0 {
		if pointer != 0 {
			return 0;
		}

		payload.clear();
	} else if payload.as_ptr() as i32 != pointer || payload.len() != length as u32 as usize {
		return 0;
	}

	let Some(event) = decode_event(kind, &payload) else {
		return 0;
	};
	let handlers =
		APPLICATION.with_borrow(|application| application.as_ref()?.tree.handlers(node, event));

	let Some((event, handlers)) = handlers else {
		return 0;
	};
	let opened = Turn::open();
	UNCHANGED.set(false);
	// Effects the handler started run before the settle, so a list it changed
	// is patched once rather than once per write.
	let mut outcome = leptoskit_reactive::batch(|| invoke(&event, &handlers));

	// A view that keeps its state in plain values is built again unless the
	// handler said the event changed nothing it shows.
	if !UNCHANGED.take() {
		Turn::update(|turn| turn.event = true);
	}

	if opened {
		Turn::close();
	}

	// A press nothing took follows the link it landed on, as a browser
	// would.
	if outcome == EventOutcome::Unhandled && matches!(event, crate::NativeEvent::Press) {
		let link =
			APPLICATION.with_borrow(|application| application.as_ref()?.tree.pressed_link(node));

		if link.is_some_and(|link| crate::links::open(&link)) {
			outcome = EventOutcome::Handled;
		}
	}

	i32::from(outcome == EventOutcome::Handled)
}

/// Synchronous ABI imports; the host copies all borrowed property bytes.
struct Imports;

impl Host for Imports {
	fn create(&mut self, id: i64, kind: i32) {
		// SAFETY: This import accepts integer values and borrows no memory.
		unsafe { node_create(id, kind) };
	}

	fn props(&mut self, id: i64, bytes: &[u8]) {
		// SAFETY: The host copies this initialized slice during the call.
		unsafe { node_set_props(id, bytes.as_ptr(), bytes.len()) };
	}

	fn insert(&mut self, parent: i64, child: i64, index: i32) {
		// SAFETY: This import accepts integer values and borrows no memory.
		unsafe { node_insert(parent, child, index) };
	}

	fn delete(&mut self, id: i64) {
		// SAFETY: This import accepts an integer value and borrows no memory.
		unsafe { node_delete(id) };
	}

	fn commit(&mut self) {
		if COMMIT.get() != Commit::Now {
			COMMIT.set(Commit::Due);
			return;
		}

		// SAFETY: This import accesses only the host's assembled tree.
		unsafe { commit() };
	}
}
