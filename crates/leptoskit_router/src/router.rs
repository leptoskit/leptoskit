//! The router: the app's current route, how it changes, and how it renders.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::task::Context;
use std::task::Poll;
use std::task::Waker;

use leptoskit_native::Arrival;
use leptoskit_native::Element;
use leptoskit_native::Role;
use leptoskit_native::components::Pressable;
use leptoskit_reactive::ArcRwSignal;
use leptoskit_reactive::Executor;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Set;
use leptoskit_reactive::provide_context;

use crate::Routable;

static NEXT_ROUTER_ID: AtomicU64 = AtomicU64::new(1);

/// Renders a route: implemented by the generated `Route`, which calls the
/// route's page and wraps it in the layouts of every directory above it.
pub trait Render: Routable {
	/// The route's page inside its layouts. Pages and layouts that declare a
	/// `navigation` prop receive `navigation`.
	fn render(&self, navigation: &Router<Self>) -> Element;
}

/// The app's current route and the way to change it.
///
/// Cloning a router is cheap, and every clone navigates the same history.
/// The current route is a reactive signal, so a reactive closure that renders
/// it, such as `move || leptoskit::web::render(router.render())` on the web,
/// updates on its own; a native host renders again after each event.
///
/// Natively, the router keeps earlier routes in memory for [`back`]. In a
/// browser, [`Router::from_browser`] uses the session history instead, so the
/// address bar and the back button follow along.
///
/// [`back`]: Router::back
pub struct Router<R: 'static> {
	inner: Arc<Inner<R>>,
}

struct Inner<R: 'static> {
	id: u64,
	current: ArcRwSignal<R>,
	history: History<R>,
	/// Shared by [`crate::navigators::Drawer`] shells across re-renders.
	drawer_open: ArcRwSignal<bool>,
	/// Incremented on every navigation so stale lazy page completions are
	/// discarded instead of overwriting the current route.
	navigation_epoch: AtomicU64,
	/// How someone came to the current route, for the heading of its screen.
	/// In a browser the page's title is said instead.
	arrival: Mutex<Arrival>,
	/// Where the last call of back leads on its screen.
	landing: Mutex<Landing>,
	/// Whether the router shows a page of a website, in a browser or on the
	/// server that writes the page first, rather than an app of its own.
	on_page: bool,
	/// Bumped whenever an async/lazy page finishes loading so reactive
	/// renderers re-render the resolved screen automatically.
	lazy_revision: ArcRwSignal<u64>,
}

/// Where someone lands on the screen they have come to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Landing {
	#[default]
	Heading,
	/// They came back from this link's target. The screen that is built next
	/// has the link, or it leads to its heading like any other.
	Looking(String),
	/// On the link with this target. A later build leaves the heading alone.
	Link(String),
}

enum History<R> {
	/// Earlier routes, oldest first.
	Memory(Mutex<Vec<R>>),
	/// The browser's session history.
	#[cfg(all(feature = "web", target_arch = "wasm32"))]
	Browser(crate::web::Browser),
}

impl<R> Clone for Router<R> {
	fn clone(&self) -> Self {
		Self {
			inner: Arc::clone(&self.inner),
		}
	}
}

impl<R> std::fmt::Debug for Router<R>
where
	R: Routable + Clone + PartialEq + Send + Sync + std::fmt::Debug + 'static,
{
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Router")
			.field("current", &self.inner.current.get_untracked())
			.finish_non_exhaustive()
	}
}

impl<R> Router<R>
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
{
	/// A router that starts at `initial` and keeps its history in memory: for
	/// native apps and tests.
	pub fn new(initial: impl Into<R>) -> Self {
		Self::in_memory(initial.into(), false)
	}

	/// A router for a page the server writes, which the browser's router takes
	/// over.
	#[cfg(all(feature = "ssr", not(target_arch = "wasm32")))]
	pub(crate) fn for_page(initial: R) -> Self {
		Self::in_memory(initial, true)
	}

	#[cfg(all(feature = "web", target_arch = "wasm32"))]
	pub(crate) fn browser(current: ArcRwSignal<R>, browser: crate::web::Browser) -> Self {
		Self {
			inner: Arc::new(Inner {
				id: NEXT_ROUTER_ID.fetch_add(1, Ordering::Relaxed),
				current,
				history: History::Browser(browser),
				drawer_open: ArcRwSignal::new(false),
				navigation_epoch: AtomicU64::new(0),
				arrival: Mutex::default(),
				landing: Mutex::default(),
				on_page: true,
				lazy_revision: ArcRwSignal::new(0),
			}),
		}
	}

	fn in_memory(initial: R, on_page: bool) -> Self {
		Self {
			inner: Arc::new(Inner {
				id: NEXT_ROUTER_ID.fetch_add(1, Ordering::Relaxed),
				current: ArcRwSignal::new(initial),
				history: History::Memory(Mutex::new(Vec::new())),
				drawer_open: ArcRwSignal::new(false),
				navigation_epoch: AtomicU64::new(0),
				arrival: Mutex::default(),
				landing: Mutex::default(),
				on_page,
				lazy_revision: ArcRwSignal::new(0),
			}),
		}
	}

	/// The current route. Reading it inside a reactive closure subscribes
	/// the closure to navigation.
	pub fn current(&self) -> R {
		self.inner.current.get()
	}

	/// Goes to `to`, keeping the current route to come back to. Navigating to
	/// the current route does nothing.
	#[cfg_attr(debug_assertions, track_caller)]
	pub fn navigate(&self, to: impl Into<R>) {
		let to = to.into();
		let current = self.inner.current.get_untracked();

		if to == current {
			return;
		}

		self.arrive(&to);

		match &self.inner.history {
			History::Memory(earlier) => {
				earlier
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.push(current);
			}
			#[cfg(all(feature = "web", target_arch = "wasm32"))]
			History::Browser(browser) => browser.push(&current.href(), &to.href()),
		}

		#[cfg(debug_assertions)]
		let caller = Some(std::panic::Location::caller());
		#[cfg(not(debug_assertions))]
		let caller = None;
		leptoskit_reactive::flight_recorder::record(
			leptoskit_reactive::flight_recorder::FlightEventKind::RouteChange,
			leptoskit_reactive::graph::current_tx(),
			Some(self.inner.current.id()),
			caller,
			None,
		);
		self.inner.navigation_epoch.fetch_add(1, Ordering::AcqRel);
		self.inner.current.set(to);
	}

	/// Goes to `to` in place of the current route, which back will not
	/// return to.
	#[cfg_attr(debug_assertions, track_caller)]
	pub fn replace(&self, to: impl Into<R>) {
		let to = to.into();
		self.arrive(&to);
		self.put(to);
	}

	/// Goes to a tab's root in place of the current route. A screen reader
	/// stays on the tab, which is still there, as in a phone's own tab bars.
	#[cfg_attr(debug_assertions, track_caller)]
	fn switch(&self, to: R) {
		self.set_arrival(Arrival::default());
		self.put(to);
	}

	#[cfg_attr(debug_assertions, track_caller)]
	fn put(&self, to: R) {
		#[cfg(all(feature = "web", target_arch = "wasm32"))]
		if let History::Browser(browser) = &self.inner.history {
			browser.replace(&self.inner.current.get_untracked().href(), &to.href());
		}

		#[cfg(debug_assertions)]
		let caller = Some(std::panic::Location::caller());
		#[cfg(not(debug_assertions))]
		let caller = None;
		leptoskit_reactive::flight_recorder::record(
			leptoskit_reactive::flight_recorder::FlightEventKind::RouteChange,
			leptoskit_reactive::graph::current_tx(),
			Some(self.inner.current.id()),
			caller,
			None,
		);
		self.inner.navigation_epoch.fetch_add(1, Ordering::AcqRel);
		self.inner.current.set(to);
	}

	/// Has a screen reader read where someone is once the screen at `to`
	/// shows. A change of the query alone, such as a filter, stays there, and
	/// this returns `false`.
	fn arrive(&self, to: &R) -> bool {
		let moves = self.inner.current.get_untracked().href().path() != to.href().path();

		if moves {
			self.set_arrival(Arrival::now());
		}

		moves
	}

	fn set_arrival(&self, arrival: Arrival) {
		*self
			.inner
			.arrival
			.lock()
			.unwrap_or_else(PoisonError::into_inner) = arrival;
		self.land(Landing::Heading);
	}

	fn land(&self, landing: Landing) {
		*self
			.inner
			.landing
			.lock()
			.unwrap_or_else(PoisonError::into_inner) = landing;
	}

	/// Whether [`back`](Self::back) has a route to return to.
	pub fn can_go_back(&self) -> bool {
		match &self.inner.history {
			History::Memory(earlier) => !earlier
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.is_empty(),
			#[cfg(all(feature = "web", target_arch = "wasm32"))]
			History::Browser(browser) => browser.can_go_back(),
		}
	}

	/// Returns to the previous route, and says whether there was one. In a
	/// browser this is the back button: the route changes when the browser
	/// reports it, a moment later.
	#[cfg_attr(debug_assertions, track_caller)]
	pub fn back(&self) -> bool {
		#[cfg(debug_assertions)]
		let caller = Some(std::panic::Location::caller());
		#[cfg(not(debug_assertions))]
		let caller = None;

		match &self.inner.history {
			History::Memory(earlier) => {
				let previous = earlier.lock().unwrap_or_else(PoisonError::into_inner).pop();
				previous.is_some_and(|previous| {
					let left = self.inner.current.get_untracked().href();

					if self.arrive(&previous) {
						self.land(Landing::Looking(left.as_str().to_owned()));
					}
					leptoskit_reactive::flight_recorder::record(
						leptoskit_reactive::flight_recorder::FlightEventKind::RouteChange,
						leptoskit_reactive::graph::current_tx(),
						Some(self.inner.current.id()),
						caller,
						None,
					);
					self.inner.navigation_epoch.fetch_add(1, Ordering::AcqRel);
					self.inner.current.set(previous);
					true
				})
			}
			#[cfg(all(feature = "web", target_arch = "wasm32"))]
			History::Browser(browser) => {
				if browser.back() {
					leptoskit_reactive::flight_recorder::record(
						leptoskit_reactive::flight_recorder::FlightEventKind::RouteChange,
						leptoskit_reactive::graph::current_tx(),
						Some(self.inner.current.id()),
						caller,
						None,
					);
					self.inner.navigation_epoch.fetch_add(1, Ordering::AcqRel);
					true
				} else {
					false
				}
			}
		}
	}

	/// The route [`back`](Self::back) would return to, without popping it.
	/// Memory history only; the browser session does not expose this.
	pub fn previous(&self) -> Option<R> {
		match &self.inner.history {
			History::Memory(earlier) => earlier
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.last()
				.cloned(),
			#[cfg(all(feature = "web", target_arch = "wasm32"))]
			History::Browser(_) => None,
		}
	}

	/// Whether a [`crate::navigators::Drawer`] shell is open.
	pub fn drawer_open(&self) -> ArcRwSignal<bool> {
		self.inner.drawer_open.clone()
	}

	/// Opens or closes the drawer chrome.
	pub fn set_drawer_open(&self, open: bool) {
		self.inner.drawer_open.set(open);
	}

	/// A link to `to`: a [`Pressable`] named `label` that navigates when
	/// pressed. On the web it renders as an `<a href>`, so it can also open in
	/// a new tab. Add its content with `child`.
	pub fn link(&self, to: impl Into<R>, label: impl Into<String>) -> Element {
		let to = to.into();
		let href = self.page_url(&to.href());
		let router = self.clone();
		Pressable(label)
			.href(href)
			.on_press(move || router.navigate(to.clone()))
	}

	/// Like [`link`](Self::link), but [`replace`](Self::replace)s, so
	/// switching sections does not stack their roots.
	pub fn link_replace(&self, to: impl Into<R>, label: impl Into<String>) -> Element {
		let to = to.into();
		let href = self.page_url(&to.href());
		let router = self.clone();
		Pressable(label)
			.href(href)
			.on_press(move || router.replace(to.clone()))
	}

	/// A link to the root of a tab, for a tab bar.
	pub(crate) fn link_tab(&self, root: R, label: impl Into<String>) -> Element {
		let href = self.page_url(&root.href());
		let router = self.clone();
		Pressable(label)
			.href(href)
			.on_press(move || router.switch(root.clone()))
	}

	/// Whether the router shows a page of a website. An app of its own has no
	/// address bar, no page title, and the platform's own tab bars around it.
	pub(crate) fn on_page(&self) -> bool {
		self.inner.on_page
	}

	/// Where `href` is on the page: under the browser's base path, or as it
	/// is natively.
	fn page_url(&self, href: &crate::Href) -> String {
		match &self.inner.history {
			History::Memory(_) => href.as_str().to_owned(),
			#[cfg(all(feature = "web", target_arch = "wasm32"))]
			History::Browser(browser) => browser.page_url(href),
		}
	}

	/// The current route's page inside its layouts.
	///
	/// In an app, a screen reader is led to the page's level 1 heading when
	/// the route changes. After [`back`](Self::back) it goes to the link that
	/// was followed from the page, if the page still has it, so someone in a
	/// long list goes on from where they were.
	pub fn render(&self) -> Element
	where
		R: Render,
	{
		let route = self.current();

		if self.on_page() {
			return route.render(self);
		}
		let arrival = *self
			.inner
			.arrival
			.lock()
			.unwrap_or_else(PoisonError::into_inner);
		let landing = self
			.inner
			.landing
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.clone();
		let to_link = matches!(landing, Landing::Link(_));
		provide_context(if to_link { Arrival::default() } else { arrival });
		let mut page = route.render(self);

		if let Landing::Looking(left) | Landing::Link(left) = landing {
			let followed = |element: &Element| {
				element.props.href() == Some(&*left) && element.props.aria().role != Some(Role::Tab)
			};

			if arrival.lead_to(&mut page, followed) {
				// Nor to a heading that is built after this.
				provide_context(Arrival::default());
				self.land(Landing::Link(left));
			} else if !to_link {
				self.land(Landing::Heading);
			}
		}

		page
	}

	fn id(&self) -> u64 {
		self.inner.id
	}

	fn navigation_epoch(&self) -> u64 {
		self.inner.navigation_epoch.load(Ordering::Acquire)
	}

	fn bump_lazy_revision(&self) {
		let next = self.inner.lazy_revision.get_untracked().wrapping_add(1);
		self.inner.lazy_revision.set(next);
	}
}

struct LazyEntry {
	epoch: u64,
	key: String,
	state: LazyLoadState,
}

enum LazyLoadState {
	Pending,
	Ready(Box<Element>),
}

thread_local! {
	static LAZY_CACHE: RefCell<HashMap<u64, LazyEntry>> = RefCell::new(HashMap::new());
}

/// Renders an async or `#[lazy]` file-route page inside synchronous
/// [`Render::render`] while keeping layouts interactive and discarding stale
/// completions after navigation.
///
/// If `load()` resolves synchronously on first poll (for instance, an
/// already-loaded `wasm-split` chunk or a non-suspending future), the page is
/// returned immediately without flashing `fallback`. Otherwise `fallback` is
/// returned while `load()` runs on [`Executor::spawn_local`], and completing
/// for the active route caches the resolved [`Element`] and triggers a
/// reactive re-render.
pub fn render_lazy<R, F, Fut>(
	navigation: &Router<R>,
	key: &str,
	fallback: impl FnOnce() -> Element,
	load: F,
) -> Element
where
	R: Routable + Clone + PartialEq + Send + Sync + 'static,
	F: FnOnce() -> Fut,
	Fut: Future<Output = Element> + 'static,
{
	// Subscribe enclosing reactive renderers (`leptoskit::web::screen`, etc.)
	// to lazy chunk completion.
	let _ = navigation.inner.lazy_revision.get();
	let router_id = navigation.id();
	let epoch = navigation.navigation_epoch();

	let cached = LAZY_CACHE.with_borrow(|cache| {
		cache.get(&router_id).and_then(|entry| {
			if entry.epoch == epoch && entry.key == key {
				match &entry.state {
					LazyLoadState::Ready(element) => Some(Some((**element).clone())),
					LazyLoadState::Pending => Some(None),
				}
			} else {
				None
			}
		})
	});

	match cached {
		Some(Some(element)) => return element,
		Some(None) => return fallback(),
		None => {}
	}

	let mut fut = Box::pin(load());
	let waker = Waker::noop();
	let mut cx = Context::from_waker(waker);

	if let Poll::Ready(element) = fut.as_mut().poll(&mut cx) {
		LAZY_CACHE.with_borrow_mut(|cache| {
			cache.insert(
				router_id,
				LazyEntry {
					epoch,
					key: key.to_owned(),
					state: LazyLoadState::Ready(Box::new(element.clone())),
				},
			);
		});
		return element;
	}

	let owned_key = key.to_owned();
	LAZY_CACHE.with_borrow_mut(|cache| {
		cache.insert(
			router_id,
			LazyEntry {
				epoch,
				key: owned_key.clone(),
				state: LazyLoadState::Pending,
			},
		);
	});

	let nav = navigation.clone();
	Executor::spawn_local(async move {
		let element = fut.await;
		// Discard completions if the user navigated away while loading.
		if nav.navigation_epoch() != epoch
			|| nav.inner.current.get_untracked().href().as_str() != owned_key
		{
			return;
		}
		LAZY_CACHE.with_borrow_mut(|cache| {
			cache.insert(
				router_id,
				LazyEntry {
					epoch,
					key: owned_key,
					state: LazyLoadState::Ready(Box::new(element)),
				},
			);
		});
		nav.bump_lazy_revision();
	});

	fallback()
}

#[cfg(test)]
mod lazy_tests {
	use std::cell::RefCell;
	use std::future::Future;
	use std::pin::Pin;
	use std::rc::Rc;
	use std::task::Context;
	use std::task::Poll;
	use std::task::Waker;

	use leptoskit_native::components::Text;
	use leptoskit_reactive::LocalCustomExecutor;
	use leptoskit_reactive::PinnedLocalFuture;

	use super::*;
	use crate::Href;
	use crate::NoMatch;
	use crate::Pattern;
	use crate::RouteUrl;
	use crate::Segment;

	#[derive(Clone, Debug, PartialEq)]
	enum TestRoute {
		Home,
		Report,
		Settings,
	}

	impl Routable for TestRoute {
		fn from_url(url: &RouteUrl) -> Result<Self, NoMatch> {
			match url.segments() {
				[] => Ok(Self::Home),
				[segment] if segment == "report" => Ok(Self::Report),
				[segment] if segment == "settings" => Ok(Self::Settings),
				_ => Err(NoMatch),
			}
		}

		fn href(&self) -> Href {
			match self {
				Self::Home => Pattern::new(&[]).static_href(),
				Self::Report => Pattern::new(&[Segment::Static("report")]).static_href(),
				Self::Settings => Pattern::new(&[Segment::Static("settings")]).static_href(),
			}
		}
	}

	struct GateState {
		ready: bool,
		waker: Option<Waker>,
	}

	struct Gate(Rc<RefCell<GateState>>);

	impl Gate {
		fn new() -> Self {
			Self(Rc::new(RefCell::new(GateState {
				ready: false,
				waker: None,
			})))
		}

		fn release(&self) {
			let mut state = self.0.borrow_mut();
			state.ready = true;
			if let Some(waker) = state.waker.take() {
				waker.wake();
			}
		}
	}

	impl Future for Gate {
		type Output = ();

		fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
			let mut state = self.0.borrow_mut();
			if state.ready {
				Poll::Ready(())
			} else {
				state.waker = Some(cx.waker().clone());
				Poll::Pending
			}
		}
	}

	struct TestQueue(Rc<RefCell<Vec<PinnedLocalFuture<()>>>>);

	impl LocalCustomExecutor for TestQueue {
		fn spawn_local(&self, fut: PinnedLocalFuture<()>) {
			self.0.borrow_mut().push(fut);
		}
	}

	fn poll_queue(queue: &Rc<RefCell<Vec<PinnedLocalFuture<()>>>>) {
		let mut tasks = std::mem::take(&mut *queue.borrow_mut());
		let waker = Waker::noop();
		let mut cx = Context::from_waker(waker);
		tasks.retain_mut(|task| task.as_mut().poll(&mut cx).is_pending());
		queue.borrow_mut().extend(tasks);
	}

	#[test]
	fn render_lazy_resolves_immediately_for_ready_futures() {
		let router = Router::<TestRoute>::new(TestRoute::Report);
		let el = render_lazy(
			&router,
			"/report",
			|| Text("Loading..."),
			|| async { Text("Loaded report") },
		);
		assert_eq!(el.props.text.as_deref(), Some("Loaded report"));
	}

	#[test]
	fn render_lazy_shows_fallback_then_updates_and_drops_stale_navigation() {
		let queue = Rc::new(RefCell::new(Vec::new()));
		Executor::init_local_custom_executor(TestQueue(Rc::clone(&queue)));

		let router = Router::<TestRoute>::new(TestRoute::Report);
		let gate = Gate::new();
		let gate_clone = Gate(Rc::clone(&gate.0));

		// First render spawns the deferred chunk and returns fallback.
		let first = render_lazy(
			&router,
			"/report",
			|| Text("Loading report..."),
			move || async move {
				gate_clone.await;
				Text("Report screen")
			},
		);
		assert_eq!(first.props.text.as_deref(), Some("Loading report..."));
		assert_eq!(queue.borrow().len(), 1);

		// A second render while still pending does not spawn a duplicate load.
		let second = render_lazy(
			&router,
			"/report",
			|| Text("Loading report..."),
			|| async { Text("Duplicate") },
		);
		assert_eq!(second.props.text.as_deref(), Some("Loading report..."));
		assert_eq!(queue.borrow().len(), 1);

		// Completing the future populates the cache and bumps lazy_revision.
		let rev_before = router.inner.lazy_revision.get_untracked();
		gate.release();
		poll_queue(&queue);
		assert_eq!(
			router.inner.lazy_revision.get_untracked(),
			rev_before.wrapping_add(1)
		);

		let resolved = render_lazy(
			&router,
			"/report",
			|| Text("Loading report..."),
			|| async { Text("Should come from cache") },
		);
		assert_eq!(resolved.props.text.as_deref(), Some("Report screen"));

		// Navigating away before a slow load finishes discards the stale result.
		router.navigate(TestRoute::Settings);
		let stale_gate = Gate::new();
		let stale_gate_clone = Gate(Rc::clone(&stale_gate.0));
		let pending_settings = render_lazy(
			&router,
			"/settings",
			|| Text("Loading settings..."),
			move || async move {
				stale_gate_clone.await;
				Text("Stale settings")
			},
		);
		assert_eq!(
			pending_settings.props.text.as_deref(),
			Some("Loading settings...")
		);

		// Navigate back to Home before settings resolves.
		router.navigate(TestRoute::Home);
		let rev_before_stale = router.inner.lazy_revision.get_untracked();
		stale_gate.release();
		poll_queue(&queue);
		assert_eq!(
			router.inner.lazy_revision.get_untracked(),
			rev_before_stale,
			"stale lazy completion must not bump revision after navigation"
		);

		Executor::clear_local_executor();
	}
}
