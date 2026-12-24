//! The web agent: reports a browser page to the local hub.
//!
//! The renderer marks each element with `data-lk-node` (its path),
//! `data-lk-key` (its cross-platform match key), `data-lk-kind`, and
//! `data-lk-source`. The agent reads those, so it never touches the render
//! path: a `MutationObserver` marks the page dirty, and a debounced flush
//! sends a snapshot only when the tree it reads has changed. The hooks
//! (`track_router`, `expose`, `track_form`, `track_queries`) wake the same
//! flush, which sends the values that changed in between snapshots; see
//! [`Outbox`]. Commands arrive on a long-poll that runs beside it.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gloo_net::http::Request;
use leptoskit_devtools_protocol::Annotation;
use leptoskit_devtools_protocol::Capability;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::Hello;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Platform;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SourceLocation;
use leptoskit_devtools_protocol::Tone;
use leptoskit_devtools_protocol::Tree;
use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::spawn_local;

use crate::registry;
use crate::registry::Sink;
use crate::registry::Slot;
use crate::report::Outbox;

/// How long the page must be quiet before a snapshot is sent.
const DEBOUNCE_MS: u32 = 150;

/// How long to wait before retrying after the hub could not be reached.
const RETRY_MS: u32 = 2_000;

/// The id of the highlight rectangle the agent draws.
const OVERLAY: &str = "leptoskit-devtools-overlay";

/// The id of the element that holds the outlines the agent draws. It is
/// outside `<body>`, so drawing them doesn't count as a change to the page.
const ANNOTATIONS: &str = "leptoskit-devtools-annotations";

/// The longest text reported for an element that isn't text, in characters.
const MAX_LABEL: usize = 200;

/// The global the `DevTools` panel reads to find this page's session.
const SESSION_GLOBAL: &str = "__LEPTOSKIT_DEVTOOLS_SESSION__";

/// Start the web agent, reporting to `hub`.
pub(crate) fn install(hub: &str, app: &str) {
	let agent = Rc::new(Agent {
		hub: hub.to_owned(),
		app: app.to_owned(),
		session: RefCell::new(None),
		after: Cell::new(0),
		outbox: RefCell::new(Outbox::default()),
		dom_changed: Cell::new(true),
		flush_pending: Cell::new(false),
		flushing: Cell::new(false),
		flush_again: Cell::new(false),
	});
	registry::install(Rc::new(Wake(Rc::clone(&agent))));
	spawn_local(async move {
		agent.connect().await;
		agent.observe();
		agent.end_with_the_page();
		agent.schedule_flush();
		agent.poll_commands().await;
	});
}

struct Agent {
	hub: String,
	app: String,
	session: RefCell<Option<SessionId>>,
	after: Cell<usize>,
	/// What the hub has, so a flush sends only what changed.
	outbox: RefCell<Outbox>,
	/// Whether the DOM changed since the last flush read the tree.
	dom_changed: Cell<bool>,
	flush_pending: Cell<bool>,
	/// Whether a flush is posting, so the next waits its turn and the hub
	/// receives batches in order.
	flushing: Cell<bool>,
	flush_again: Cell<bool>,
}

/// The agent as the hooks' [`Sink`]: a change schedules a flush.
struct Wake(Rc<Agent>);

impl Sink for Wake {
	fn wake(&self) {
		self.0.schedule_flush();
	}
}

impl Agent {
	/// Open a session, retrying until the hub answers.
	async fn connect(&self) {
		let mut capabilities = vec![
			Capability::Tree,
			Capability::Picking,
			Capability::Annotations,
		];
		capabilities.extend(registry::capabilities());
		let hello = Hello::new(self.app.clone(), Platform::Web, None, capabilities);

		loop {
			match post_json::<_, SessionId>(&format!("{}/agent/sessions", self.hub), &hello).await {
				Ok(session) => {
					let _ = js_sys::Reflect::set(
						&js_sys::global(),
						&SESSION_GLOBAL.into(),
						&session.0.clone().into(),
					);
					*self.session.borrow_mut() = Some(session);
					self.after.set(0);
					self.outbox.borrow_mut().reset();
					return;
				}
				Err(error) => {
					web_sys::console::debug_1(&format!("[devtools] {error}").into());
					gloo_timers::future::TimeoutFuture::new(RETRY_MS).await;
				}
			}
		}
	}

	fn session(&self) -> Option<String> {
		self.session
			.borrow()
			.as_ref()
			.map(|session| session.0.clone())
	}

	/// Mark the page dirty whenever the DOM changes.
	fn observe(self: &Rc<Self>) {
		let agent = Rc::clone(self);
		let callback = Closure::<dyn FnMut()>::new(move || {
			agent.dom_changed.set(true);
			agent.schedule_flush();
			draw_annotations();
		});
		let Ok(observer) = web_sys::MutationObserver::new(callback.as_ref().unchecked_ref()) else {
			return;
		};
		// The observer lives as long as the page.
		callback.forget();
		let options = web_sys::MutationObserverInit::new();
		options.set_child_list(true);
		options.set_subtree(true);

		options.set_attributes(true);
		options.set_character_data(true);

		if let Some(body) = document().and_then(|document| document.body()) {
			let _ = observer.observe_with_options(&body, &options);
		}

		follow_elements();
	}

	/// Tell the hub when the page goes away, so a reload doesn't leave its
	/// old session listed until that expires. A page the browser brings back
	/// finds its session gone, and opens a new one.
	fn end_with_the_page(self: &Rc<Self>) {
		let agent = Rc::clone(self);
		let ended = Closure::<dyn FnMut()>::new(move || {
			if let (Some(window), Some(session)) = (web_sys::window(), agent.session()) {
				let url = format!("{}/agent/sessions/{session}/end", agent.hub);
				// The hub only takes JSON, which a page of another site
				// can't send it without asking.
				let kind = web_sys::BlobPropertyBag::new();
				kind.set_type("application/json");
				let body = web_sys::Blob::new_with_str_sequence_and_options(
					&js_sys::Array::of1(&"{}".into()),
					&kind,
				);
				let _ = window
					.navigator()
					.send_beacon_with_opt_blob(&url, body.ok().as_ref());
			}
		});

		if let Some(window) = web_sys::window() {
			let _ =
				window.add_event_listener_with_callback("pagehide", ended.as_ref().unchecked_ref());
		}

		// The listener lives as long as the page.
		ended.forget();
	}

	fn schedule_flush(self: &Rc<Self>) {
		if self.flush_pending.replace(true) {
			return;
		}

		let agent = Rc::clone(self);
		spawn_local(async move {
			gloo_timers::future::TimeoutFuture::new(DEBOUNCE_MS).await;
			agent.flush_pending.set(false);
			if agent.flushing.replace(true) {
				// The flush in progress runs again once its post is done.
				agent.flush_again.set(true);
				return;
			}
			loop {
				agent.flush().await;
				if !agent.flush_again.replace(false) {
					break;
				}
			}

			agent.flushing.set(false);
		});
	}

	/// Send what changed: a snapshot when the hub needs one or the tree
	/// changed, and the changed values otherwise.
	async fn flush(&self) {
		let Some(session) = self.session() else {
			return;
		};
		let dom_changed = self.dom_changed.replace(false);
		let batch = self.outbox.borrow().batch(dom_changed, tree);
		let Some(mut batch) = batch else {
			return;
		};
		// Without a tracked router, a snapshot still shows the page's path.
		if let Some(Event::Snapshot { snapshot }) = batch.events.first_mut()
			&& snapshot.route.is_none()
		{
			snapshot.route = web_sys::window().and_then(|window| window.location().pathname().ok());
		}

		if post(&self.events_url(&session), &batch.events)
			.await
			.is_ok()
		{
			self.outbox.borrow_mut().sent(batch);
		} else {
			self.outbox.borrow_mut().reset();
		}
	}

	fn events_url(&self, session: &str) -> String {
		format!("{}/agent/sessions/{session}/events", self.hub)
	}

	/// Long-poll for commands for as long as the page lives, opening a new
	/// session when the hub forgets this one (it restarted, or the tab slept
	/// past the session's expiry).
	async fn poll_commands(self: Rc<Self>) {
		loop {
			let Some(session) = self.session() else {
				self.connect().await;
				// The new session starts with a fresh snapshot.
				self.schedule_flush();
				continue;
			};
			let url = format!(
				"{}/agent/sessions/{session}/commands?after={}",
				self.hub,
				self.after.get()
			);

			match get::<Vec<Command>>(&url).await {
				Ok(commands) => {
					self.after.set(self.after.get() + commands.len());
					for command in commands {
						self.apply(command);
					}
				}
				Err(Failure::Gone) => {
					*self.session.borrow_mut() = None;
				}
				Err(Failure::Other(error)) => {
					web_sys::console::debug_1(&format!("[devtools] {error}").into());
					gloo_timers::future::TimeoutFuture::new(RETRY_MS).await;
				}
			}
		}
	}

	fn apply(self: &Rc<Self>, command: Command) {
		match command {
			Command::Highlight { key } | Command::Select { key, .. } => highlight(&key.0),

			Command::Annotate { annotations } => annotate(annotations),
			Command::Pick { on } if on => self.start_picking(),
			Command::Pick { .. } => stop_picking(),
			Command::RequestSnapshot | Command::InspectReactiveGraph => {
				self.outbox.borrow_mut().reset();
				self.schedule_flush();
			}
			// Without a tracked router the page can still open an address, as
			// typing it would.
			Command::Navigate { href } if !registry::reports(&Slot::Route) => {
				let is_here = href.starts_with('/') && !href.starts_with("//");

				if let Some(window) = web_sys::window().filter(|_| is_here) {
					let _ = window.location().set_href(&href);
				}
			}
			Command::Navigate { .. }
			| Command::InvalidateQuery { .. }
			| Command::RefetchQuery { .. }
			| Command::SetQueryData { .. }
			| Command::SetState { .. } => {
				if let Err(message) = registry::apply(&command) {
					web_sys::console::warn_1(&format!("[devtools] {message}").into());
				}
			}
			// A review draws its panel around a web app, not over it.
			Command::SetClasses { .. }
			| Command::StartProfiling
			| Command::StopProfiling
			| Command::Panel { .. } => {}
		}
	}

	fn start_picking(self: &Rc<Self>) {
		if PICKING.with(Cell::get) {
			return;
		}

		PICKING.with(|picking| picking.set(true));
		let agent = Rc::clone(self);
		let closure =
			Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |event: web_sys::MouseEvent| {
				let Some(element) = event
					.target()
					.and_then(|target| target.dyn_into::<web_sys::Element>().ok())
					.and_then(|target| target.closest("[data-lk-node]").ok().flatten())
				else {
					return;
				};
				// The pick replaces the click: the app never sees it.
				event.prevent_default();
				event.stop_propagation();
				let path = element.get_attribute("data-lk-node").unwrap_or_default();
				let key = element.get_attribute("data-lk-key").unwrap_or_default();
				highlight(&key);
				stop_picking();
				let Some(session) = agent.session() else {
					return;
				};
				let url = agent.events_url(&session);
				spawn_local(async move {
					let event = Event::Picked {
						node: NodeRef::Web(path),
						key: MatchKey::new(key),
					};
					let _ = post(&url, &[event]).await;
				});
			});

		if let Some(document) = document() {
			// Capture, so the pick runs before the app's own handlers.
			let _ = document.add_event_listener_with_callback_and_bool(
				"click",
				closure.as_ref().unchecked_ref(),
				true,
			);
		}

		PICK_LISTENER.with(|listener| *listener.borrow_mut() = Some(closure));
	}
}

type PickListener = RefCell<Option<Closure<dyn FnMut(web_sys::MouseEvent)>>>;

thread_local! {
	static PICKING: Cell<bool> = const { Cell::new(false) };
	static PICK_LISTENER: PickListener = const { RefCell::new(None) };
	static ANNOTATED: RefCell<Vec<Annotation>> = const { RefCell::new(Vec::new()) };
}

fn document() -> Option<web_sys::Document> {
	web_sys::window().and_then(|window| window.document())
}

fn stop_picking() {
	PICKING.with(|picking| picking.set(false));
	PICK_LISTENER.with(|listener| {
		let Some(closure) = listener.borrow_mut().take() else {
			return;
		};
		if let Some(document) = document() {
			let _ = document.remove_event_listener_with_callback_and_bool(
				"click",
				closure.as_ref().unchecked_ref(),
				true,
			);
		}
	});
}

/// Draw the highlight rectangle over the element with `key`, or remove it
/// when no element has that key.
fn highlight(key: &str) {
	let Some(document) = document() else {
		return;
	};
	let target = (!key.is_empty())
		.then(|| {
			document
				.query_selector(&format!("[data-lk-key=\"{key}\"]"))
				.ok()
				.flatten()
		})
		.flatten();
	let Some(target) = target else {
		if let Some(overlay) = document.get_element_by_id(OVERLAY) {
			overlay.remove();
		}

		return;
	};
	let overlay = document.get_element_by_id(OVERLAY).or_else(|| {
		let overlay = document.create_element("div").ok()?;
		overlay.set_id(OVERLAY);
		document.body()?.append_child(&overlay).ok()?;
		Some(overlay)
	});

	let Some(overlay) = overlay else {
		return;
	};
	let rect = target.get_bounding_client_rect();
	let style = format!(
		"position:fixed;left:{}px;top:{}px;width:{}px;height:{}px;outline:2px solid \
		 #e500ff;background:#e500ff22;pointer-events:none;z-index:2147483647",
		rect.x(),
		rect.y(),
		rect.width(),
		rect.height()
	);
	let _ = overlay.set_attribute("style", &style);
}

/// The element with `key`.
fn element_with_key(document: &web_sys::Document, key: &str) -> Option<web_sys::Element> {
	// A key is written into a selector, so one that could end the string is
	// no key of ours.
	if key.is_empty() || key.contains(['"', '\\']) {
		return None;
	}

	document
		.query_selector(&format!("[data-lk-key=\"{key}\"]"))
		.ok()
		.flatten()
}

/// Outlines elements in place of the ones outlined before, and brings the
/// first one to look at into view.
fn annotate(annotations: Vec<Annotation>) {
	let first = annotations
		.iter()
		.find(|annotation| annotation.tone == Tone::Look)
		.map(|annotation| annotation.key.clone());
	ANNOTATED.with(|annotated| *annotated.borrow_mut() = annotations);

	if let Some(element) = first
		.zip(document())
		.and_then(|(key, document)| element_with_key(&document, key.as_str()))
		&& !is_in_view(&element.get_bounding_client_rect())
	{
		element.scroll_into_view_with_bool(false);
	}

	draw_annotations();
}

fn is_in_view(rect: &web_sys::DomRect) -> bool {
	let size = |value: Result<wasm_bindgen::JsValue, _>| {
		value.ok().and_then(|value| value.as_f64()).unwrap_or(0.0)
	};
	let Some(window) = web_sys::window() else {
		return true;
	};
	rect.bottom() > 0.0
		&& rect.right() > 0.0
		&& rect.top() < size(window.inner_height())
		&& rect.left() < size(window.inner_width())
}

/// Keeps the outlines on their elements while the page scrolls and resizes.
fn follow_elements() {
	let Some(window) = web_sys::window() else {
		return;
	};
	let redraw = Closure::<dyn FnMut()>::new(draw_annotations);
	let listener = redraw.as_ref().unchecked_ref();
	// Capture, since a scroll inside the page doesn't bubble.
	let _ = window.add_event_listener_with_callback_and_bool("scroll", listener, true);
	let _ = window.add_event_listener_with_callback("resize", listener);
	// The listeners live as long as the page.
	redraw.forget();
}

/// Draws the outlines where their elements are now.
fn draw_annotations() {
	let Some(document) = document() else {
		return;
	};
	let annotations = ANNOTATED.with(|annotated| annotated.borrow().clone());
	let holder = document.get_element_by_id(ANNOTATIONS);

	if annotations.is_empty() {
		if let Some(holder) = holder {
			holder.remove();
		}

		return;
	}

	let holder = holder.or_else(|| {
		let holder = document.create_element("div").ok()?;
		holder.set_id(ANNOTATIONS);
		let _ = holder.set_attribute("aria-hidden", "true");
		let _ = holder.set_attribute(
			"style",
			"position:fixed;inset:0;overflow:hidden;pointer-events:none;z-index:2147483646",
		);
		document.document_element()?.append_child(&holder).ok()?;
		Some(holder)
	});
	let Some(holder) = holder else {
		return;
	};
	holder.set_text_content(None);

	for annotation in annotations {
		let Some(target) = element_with_key(&document, annotation.key.as_str()) else {
			continue;
		};
		let rect = target.get_bounding_client_rect();

		if rect.width() > 0.0 && rect.height() > 0.0 && is_in_view(&rect) {
			let _ = outline(&document, &holder, &annotation, &rect);
		}
	}
}

/// Adds one outline and its label. The label sits on the outline's top edge,
/// at the end where there is mostly no text, or inside it at the top of the
/// page.
fn outline(
	document: &web_sys::Document,
	holder: &web_sys::Element,
	annotation: &Annotation,
	rect: &web_sys::DomRect,
) -> Option<()> {
	let color = match annotation.tone {
		Tone::Look => "#c2410c",
		Tone::Added => "#15803d",
		Tone::Removed => "#b91c1c",
		Tone::Changed => "#1d4ed8",
	};
	let line = if annotation.tone == Tone::Removed {
		"dashed"
	} else {
		"solid"
	};
	let frame = document.create_element("div").ok()?;
	frame
		.set_attribute(
			"style",
			&format!(
				"position:absolute;left:{}px;top:{}px;width:{}px;height:{}px;box-sizing:border-box;\
				 border:2px {line} {color};border-radius:6px;background:{color}14",
				rect.x() - 3.0,
				rect.y() - 3.0,
				rect.width() + 6.0,
				rect.height() + 6.0
			),
		)
		.ok()?;

	if !annotation.label.is_empty() {
		let label = document.create_element("div").ok()?;
		let top = if rect.y() < 14.0 { 0.0 } else { -12.0 };
		label
			.set_attribute(
				"style",
				&format!(
					"position:absolute;right:6px;top:{top}px;max-width:calc(100% - 12px);overflow:hidden;\
					 text-overflow:ellipsis;white-space:nowrap;padding:2px 7px;border-radius:5px;\
					 background:{color};color:#fff;font:600 11px/16px system-ui,sans-serif"
				),
			)
			.ok()?;
		label.set_text_content(Some(&annotation.label));
		frame.append_child(&label).ok()?;
	}

	holder.append_child(&frame).ok()?;
	Some(())
}

/// The words an element shows: its text when nothing inside it is an element
/// of its own, or the name it has for assistive technology.
fn words(element: &web_sys::Element) -> Option<String> {
	let is_text = element.get_attribute("data-lk-kind").as_deref() == Some("Text");

	if is_text {
		return element.text_content();
	}

	let holds_others = element
		.query_selector("[data-lk-node]")
		.ok()
		.flatten()
		.is_some();
	let shown = (!holds_others)
		.then(|| element.text_content())
		.flatten()
		.filter(|text| !text.trim().is_empty());
	let named = || {
		["aria-label", "placeholder", "alt", "title"]
			.into_iter()
			.find_map(|name| element.get_attribute(name))
			.filter(|name| !name.trim().is_empty())
	};
	shown
		.or_else(named)
		.map(|text| text.trim().chars().take(MAX_LABEL).collect())
}

/// The tree the renderer marked up.
fn tree() -> Tree {
	let mut nodes = Vec::new();
	let mut root = None;
	let mut children: BTreeMap<String, Vec<NodeRef>> = BTreeMap::new();

	for (path, element) in dom_nodes() {
		match parent_path(&path) {
			Some(parent) => {
				children
					.entry(parent)
					.or_default()
					.push(NodeRef::Web(path.clone()));
			}
			None => root = root.or_else(|| Some(NodeRef::Web(path.clone()))),
		}

		nodes.push(node_for(&element, &path));
	}

	for node in &mut nodes {
		if let NodeRef::Web(path) = &node.id {
			node.children = children.remove(path).unwrap_or_default();
		}
	}

	Tree {
		root: root.unwrap_or_else(|| NodeRef::Web(String::new())),
		nodes,
	}
}

fn dom_nodes() -> Vec<(String, web_sys::Element)> {
	let mut found = Vec::new();
	let Some(elements) =
		document().and_then(|document| document.query_selector_all("[data-lk-node]").ok())
	else {
		return found;
	};

	for index in 0..elements.length() {
		let Some(element) = elements
			.item(index)
			.and_then(|node| node.dyn_into::<web_sys::Element>().ok())
		else {
			continue;
		};
		let path = element.get_attribute("data-lk-node").unwrap_or_default();
		found.push((path, element));
	}

	found
}

/// The parent of a node path: `.0.1` is a child of `.0`, which is a child of
/// the root, whose path is empty.
fn parent_path(path: &str) -> Option<String> {
	path.rfind('.').map(|at| path[..at].to_owned())
}

/// A `file:line:column` attribute as a source location.
fn source(text: &str) -> Option<SourceLocation> {
	let mut parts = text.rsplitn(3, ':');
	let column = parts.next()?.parse().ok()?;
	let line = parts.next()?.parse().ok()?;
	let file = parts.next()?.to_owned();
	Some(SourceLocation { file, line, column })
}

fn node_for(element: &web_sys::Element, path: &str) -> Node {
	let rect = element.get_bounding_client_rect();
	Node {
		id: NodeRef::Web(path.to_owned()),
		key: MatchKey::new(
			element
				.get_attribute("data-lk-key")
				.unwrap_or_else(|| path.to_owned()),
		),
		parent: parent_path(path).map(NodeRef::Web),
		kind: element
			.get_attribute("data-lk-kind")
			.unwrap_or_else(|| element.tag_name().to_lowercase()),
		source: element
			.get_attribute("data-lk-source")
			.as_deref()
			.and_then(source),
		frame: Some(Frame {
			x: rect.x() as f32,
			y: rect.y() as f32,
			width: rect.width() as f32,
			height: rect.height() as f32,
		}),
		classes: element
			.class_name()
			.split_whitespace()
			.map(str::to_owned)
			.collect(),
		text: words(element),
		children: Vec::new(),
		component: element.get_attribute("data-lk-component"),
		styles: Vec::new(),
	}
}

/// Why a request to the hub failed.
enum Failure {
	/// The hub no longer knows the session.
	Gone,
	/// Anything else: the hub is down, or answered with an error.
	Other(String),
}

async fn get<R: DeserializeOwned>(url: &str) -> Result<R, Failure> {
	let response = Request::get(url)
		.send()
		.await
		.map_err(|error| Failure::Other(error.to_string()))?;

	if response.status() == 404 {
		return Err(Failure::Gone);
	}

	if !response.ok() {
		return Err(Failure::Other(response.text().await.unwrap_or_default()));
	}

	response
		.json::<R>()
		.await
		.map_err(|error| Failure::Other(error.to_string()))
}

async fn post_json<T: Serialize, R: DeserializeOwned>(url: &str, body: &T) -> Result<R, String> {
	let response = Request::post(url)
		.header("content-type", "application/json")
		.json(body)
		.map_err(|error| error.to_string())?
		.send()
		.await
		.map_err(|error| error.to_string())?;

	if !response.ok() {
		return Err(response.text().await.unwrap_or_default());
	}

	response
		.json::<R>()
		.await
		.map_err(|error| error.to_string())
}

async fn post<T: Serialize>(url: &str, body: &T) -> Result<(), String> {
	let response = Request::post(url)
		.header("content-type", "application/json")
		.json(body)
		.map_err(|error| error.to_string())?
		.send()
		.await
		.map_err(|error| error.to_string())?;

	if response.status() != 204 && !response.ok() {
		return Err(response.text().await.unwrap_or_default());
	}

	Ok(())
}
