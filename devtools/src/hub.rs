//! Talking to the `DevTools` hub.
//!
//! - **Browser (`web`):** `fetch` and `EventSource` on the page's own origin:
//!   - `GET /api/hub`, `GET /api/sessions`, and `GET /api/sessions/{id}` load
//!     every session once.
//!   - `GET /api/stream` streams every change after that.
//!   - `POST /api/sessions/{id}/commands` sends a command, as JSON.
//! - **Desktop (`native`):** `leptoskit_plugin_http` against the configured hub
//!   base URL (default `http://127.0.0.1:7340`), polling `GET /api/sessions`
//!   and the selected session while the window is visible, and remembering the
//!   last hub address in `leptoskit_plugin_store`.
//!
//! # The `DevTools` panel
//!
//! With `?embed=panel`, the page is framed by the browser `DevTools` panel,
//! which knows the inspected tab's session:
//!
//! 1. On load the page posts `{type: "leptoskit-devtools-ready"}` to
//!    `window.parent`. The message carries no data, so its target origin is
//!    `*`.
//! 2. The panel answers with `{type: "leptoskit-devtools-session", session:
//!    "<id>"}`. The page accepts it only when `event.source` is
//!    `window.parent`, and shows that session, waiting for it if the hub has
//!    not reported it yet. The panel may send it again whenever the inspected
//!    tab changes session.
//! 3. When no session is named within [`PANEL_WAIT_MS`], the page shows the
//!    newest web session, and still switches to the named one if it appears.
//!
//! On the host, for tests, commands, editor links, and desktop connection
//! requests are recorded instead.

pub use imp::CAN_COPY;
pub use imp::copy;
#[cfg(all(target_arch = "wasm32", feature = "web"))]
pub(crate) use imp::get;
pub use imp::open;
#[cfg(all(target_arch = "wasm32", feature = "web"))]
pub(crate) use imp::post;
pub use imp::reconnect;
pub use imp::refresh_now;
pub use imp::retry;
pub use imp::save_setting;
pub use imp::save_theme;
pub use imp::saved_setting;
pub use imp::saved_theme;
pub use imp::send;
#[cfg(all(target_arch = "wasm32", any(feature = "web", feature = "native")))]
pub use imp::start;
#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
pub use imp::take_copied;
#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
pub use imp::take_opened;
#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
pub use imp::take_reconnected;
#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
pub use imp::take_retries;
#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
pub use imp::take_sent;

/// How long the panel has to name a session before the page picks one.
pub const PANEL_WAIT_MS: i32 = 1500;

/// The message the page posts to the panel when it is ready.
pub const READY: &str = "leptoskit-devtools-ready";

/// The message the panel answers with, naming the inspected tab's session.
pub const SESSION: &str = "leptoskit-devtools-session";

/// Pure request construction, response decoding, and polling application for
/// the native desktop transport. Compiled on every target so host tests verify
/// the exact same logic the native guest runs.
pub mod native {
	use std::collections::BTreeMap;
	use std::collections::BTreeSet;
	use std::fmt::Write as _;
	use std::future::Future;

	use leptoskit_devtools_protocol::Command;
	use leptoskit_devtools_protocol::Platform;
	use leptoskit_devtools_protocol::SessionId;
	use leptoskit_devtools_protocol::SessionInfo;
	use leptoskit_devtools_protocol::SessionState;
	use leptoskit_devtools_protocol::SessionView;
	use serde::de::DeserializeOwned;

	use crate::model::Connection;
	use crate::model::HubInfo;
	use crate::model::Model;

	/// Default loopback hub address started by `leptoskit dev`.
	pub const DEFAULT_ADDRESS: &str = "http://127.0.0.1:7340";

	/// Poll interval when the host reports window visibility (paused while hidden).
	pub const POLL_VISIBLE_MS: u64 = 500;

	/// Poll interval when the host does not report window visibility.
	pub const POLL_UNTRACKED_MS: u64 = 1_000;

	/// Settings store key used to remember the last hub address across launches.
	pub const ADDRESS_STORE_KEY: &str = "hub_address";

	/// HTTP method used by the native hub transport.
	#[derive(Clone, Copy, Debug, PartialEq, Eq)]
	pub enum HttpMethod {
		/// `GET`
		Get,
		/// `POST`
		Post,
	}

	/// A platform-neutral HTTP request produced by the native transport.
	#[derive(Clone, Debug, PartialEq, Eq)]
	pub struct HttpRequest {
		/// HTTP method.
		pub method: HttpMethod,
		/// Absolute URL.
		pub url: String,
		/// Request headers as `(name, value)` pairs.
		pub headers: Vec<(String, String)>,
		/// Request body bytes.
		pub body: Vec<u8>,
	}

	/// A platform-neutral HTTP response consumed by the native transport.
	#[derive(Clone, Debug, PartialEq, Eq)]
	pub struct HttpResponse {
		/// Numeric HTTP status code.
		pub status: u16,
		/// Response body bytes.
		pub body: Vec<u8>,
	}

	/// One completed poll of the hub.
	#[derive(Clone, Debug, PartialEq)]
	pub struct PollResult {
		/// Hub metadata from `GET /api/hub` (or cached from an earlier poll).
		pub hub: HubInfo,
		/// Current session summaries from `GET /api/sessions`.
		pub infos: Vec<SessionInfo>,
		/// Full session states fetched on this poll.
		pub fetched: BTreeMap<SessionId, SessionState>,
	}

	/// Validates and normalizes a hub base URL entered by the user.
	///
	/// Accepts `http://host:port` (or bare `host:port`, normalized to `http://`)
	/// with an optional trailing slash and explicit port `1..=65535`. Rejects
	/// credentials, paths, queries, fragments, and unsupported schemes.
	///
	/// # Errors
	///
	/// Returns a plain-language hint explaining what is wrong with `input`.
	pub fn parse_hub_address(input: &str) -> Result<String, &'static str> {
		let trimmed = input.trim();

		if trimmed.is_empty() {
			return Err("Enter a hub address, such as http://127.0.0.1:7340.");
		}

		let (scheme, rest) = if let Some(rest) = trimmed
			.strip_prefix("http://")
			.or_else(|| strip_ascii_prefix(trimmed, "http://"))
		{
			("http", rest)
		} else if let Some(rest) = trimmed
			.strip_prefix("https://")
			.or_else(|| strip_ascii_prefix(trimmed, "https://"))
		{
			("https", rest)
		} else if trimmed.contains("://") {
			return Err("Use an http:// address, such as http://127.0.0.1:7340.");
		} else {
			("http", trimmed)
		};

		if rest
			.bytes()
			.any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b'\\')
		{
			return Err("The hub address cannot contain spaces or control characters.");
		}

		if rest.contains('@') {
			return Err("The hub address cannot contain credentials.");
		}

		if rest.contains('?') || rest.contains('#') {
			return Err("Enter only the hub origin, without a query or fragment.");
		}

		let authority = rest.trim_end_matches('/');

		if authority.contains('/') {
			return Err("Enter only the hub origin, without a path.");
		}

		let (host, port_str) = if let Some(after_open) = authority.strip_prefix('[') {
			let Some((inside, after_close)) = after_open.split_once(']') else {
				return Err("Close the IPv6 address with `]`, such as http://[::1]:7340.");
			};

			if inside.is_empty()
				|| !inside
					.bytes()
					.all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
			{
				return Err("Enter a valid IPv6 address, such as http://[::1]:7340.");
			}

			let Some(port_str) = after_close.strip_prefix(':') else {
				return Err("Include the hub port, such as http://[::1]:7340.");
			};
			(format!("[{}]", inside.to_ascii_lowercase()), port_str)
		} else {
			let Some((host, port_str)) = authority.split_once(':') else {
				return Err("Include the hub port, such as http://127.0.0.1:7340.");
			};

			if host.is_empty()
				|| host.starts_with('.')
				|| host.ends_with('.')
				|| host.starts_with('-')
				|| host.ends_with('-')
				|| !host
					.bytes()
					.all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
			{
				return Err("Enter a valid host, such as 127.0.0.1 or localhost.");
			}

			(host.to_ascii_lowercase(), port_str)
		};

		let port: u16 = port_str
			.parse()
			.ok()
			.filter(|port| *port != 0)
			.ok_or("Enter a port from 1 to 65535.")?;

		Ok(format!("{scheme}://{host}:{port}"))
	}

	fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
		let head = text.get(..prefix.len())?;
		head.eq_ignore_ascii_case(prefix)
			.then(|| &text[prefix.len()..])
	}

	/// Percent-encodes one URI path segment (matching RFC 3986 unreserved bytes).
	#[must_use]
	pub fn percent_encode_segment(segment: &str) -> String {
		let mut encoded = String::with_capacity(segment.len());

		for byte in segment.bytes() {
			if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
				encoded.push(char::from(byte));
			} else {
				let _ = write!(encoded, "%{byte:02X}");
			}
		}

		encoded
	}

	/// Builds `GET /api/hub`.
	#[must_use]
	pub fn hub_info_request(base: &str) -> HttpRequest {
		get_request(format!("{}/api/hub", base.trim_end_matches('/')))
	}

	/// Builds `GET /api/sessions`.
	#[must_use]
	pub fn sessions_request(base: &str) -> HttpRequest {
		get_request(format!("{}/api/sessions", base.trim_end_matches('/')))
	}

	/// Builds `GET /api/sessions/{id}`.
	#[must_use]
	pub fn session_state_request(base: &str, id: &SessionId) -> HttpRequest {
		get_request(format!(
			"{}/api/sessions/{}",
			base.trim_end_matches('/'),
			percent_encode_segment(id.as_str())
		))
	}

	/// Builds `POST /api/sessions/{id}/commands` with `Content-Type: application/json`.
	///
	/// # Errors
	///
	/// When `command` cannot be serialized to JSON.
	pub fn send_command_request(
		base: &str,
		id: &SessionId,
		command: &Command,
	) -> Result<HttpRequest, String> {
		let body = serde_json::to_vec(command).map_err(|error| error.to_string())?;
		Ok(HttpRequest {
			method: HttpMethod::Post,
			url: format!(
				"{}/api/sessions/{}/commands",
				base.trim_end_matches('/'),
				percent_encode_segment(id.as_str())
			),
			headers: vec![
				("accept".to_owned(), "application/json".to_owned()),
				("content-type".to_owned(), "application/json".to_owned()),
			],
			body,
		})
	}

	fn get_request(url: String) -> HttpRequest {
		HttpRequest {
			method: HttpMethod::Get,
			url,
			headers: vec![("accept".to_owned(), "application/json".to_owned())],
			body: Vec::new(),
		}
	}

	/// Decodes a JSON response body or extracts the hub's error message.
	///
	/// # Errors
	///
	/// When the HTTP status is not 2xx or the body is not valid JSON for `T`.
	pub fn decode_response<T: DeserializeOwned>(response: &HttpResponse) -> Result<T, String> {
		check_status(response)?;
		serde_json::from_slice(&response.body).map_err(|error| error.to_string())
	}

	/// Verifies a 2xx response with no required body (such as `204 No Content`).
	///
	/// # Errors
	///
	/// When the HTTP status is not 2xx.
	pub fn check_empty_response(response: &HttpResponse) -> Result<(), String> {
		check_status(response)
	}

	fn check_status(response: &HttpResponse) -> Result<(), String> {
		if (200..300).contains(&response.status) {
			return Ok(());
		}

		let text = String::from_utf8_lossy(&response.body);
		let message = serde_json::from_str::<serde_json::Value>(&text)
			.ok()
			.and_then(|json| json["error"].as_str().map(str::to_owned))
			.unwrap_or_else(|| text.into_owned());
		let trimmed = message.trim();

		if trimmed.is_empty() {
			Err(format!("HTTP {}", response.status))
		} else {
			Err(format!("{trimmed} ({})", response.status))
		}
	}

	/// Chooses which sessions need `GET /api/sessions/{id}` on this poll:
	/// the active/selected session (or the one that will be selected by
	/// default), plus any newly discovered session not yet in `known`.
	#[must_use]
	pub fn sessions_to_fetch(
		infos: &[SessionInfo],
		current: Option<&SessionId>,
		wanted: Option<&SessionId>,
		known: &BTreeSet<SessionId>,
	) -> Vec<SessionId> {
		let mut fetch = Vec::new();
		let mut seen = BTreeSet::new();
		let mut push = |id: &SessionId| {
			if seen.insert(id.clone()) {
				fetch.push(id.clone());
			}
		};

		let target = wanted
			.filter(|id| infos.iter().any(|info| &info.id == *id))
			.or_else(|| current.filter(|id| infos.iter().any(|info| &info.id == *id)))
			.or_else(|| default_session(infos));

		if let Some(target) = target {
			push(target);
		}

		for info in infos {
			if !known.contains(&info.id) {
				push(&info.id);
			}
		}

		fetch
	}

	fn default_session(infos: &[SessionInfo]) -> Option<&SessionId> {
		let newest = |web: bool| {
			infos
				.iter()
				.filter(|info| !web || info.hello.platform == Platform::Web)
				.max_by_key(|info| info.connected_at_ms)
				.map(|info| &info.id)
		};

		newest(true).or_else(|| newest(false))
	}

	/// Runs one poll cycle against `base` using `send`: fetches `/api/hub` when
	/// not cached, fetches `/api/sessions`, and fetches `/api/sessions/{id}`
	/// for the selected and newly discovered sessions.
	///
	/// # Errors
	///
	/// When `/api/hub` or `/api/sessions` fails or returns invalid data.
	pub async fn poll_hub<F, Fut>(
		base: &str,
		cached_hub: Option<HubInfo>,
		current: Option<&SessionId>,
		wanted: Option<&SessionId>,
		known: &BTreeSet<SessionId>,
		send: F,
	) -> Result<PollResult, String>
	where
		F: Fn(HttpRequest) -> Fut,
		Fut: Future<Output = Result<HttpResponse, String>>,
	{
		let hub = match cached_hub {
			Some(hub) => hub,
			None => {
				let response = send(hub_info_request(base)).await?;
				decode_response::<HubInfo>(&response)?
			}
		};

		let sessions_response = send(sessions_request(base)).await?;
		let infos: Vec<SessionInfo> = decode_response(&sessions_response)?;
		let to_fetch = sessions_to_fetch(&infos, current, wanted, known);
		let mut fetched = BTreeMap::new();

		for id in to_fetch {
			// A session that ended between listing and reading is skipped; the
			// next poll drops it from the list.
			if let Ok(response) = send(session_state_request(base, &id)).await
				&& let Ok(state) = decode_response::<SessionState>(&response)
			{
				fetched.insert(id, state);
			}
		}

		Ok(PollResult {
			hub,
			infos,
			fetched,
		})
	}

	/// Applies a successful poll result through the same `Model::load` path the
	/// web transport uses, preserving cached views for unselected sessions that
	/// were not re-fetched on this tick.
	pub fn apply_poll_success(model: &mut Model, poll: PollResult) {
		let PollResult {
			hub,
			infos,
			mut fetched,
		} = poll;
		let states: Vec<SessionState> = infos
			.into_iter()
			.map(|info| {
				if let Some(state) = fetched.remove(&info.id) {
					state
				} else {
					let view = model
						.sessions
						.get(&info.id)
						.map_or_else(SessionView::default, |live| live.view.clone());
					SessionState { info, view }
				}
			})
			.collect();

		model.hub = Some(hub);
		model.connection = Connection::Live;

		if let Some(desktop) = &mut model.desktop {
			desktop.error = None;
		}

		model.load(states);
		model.reselect();
	}

	/// Records a failed poll on `model`.
	pub fn apply_poll_error(model: &mut Model, error: String) {
		model.connection = Connection::Lost;

		if let Some(desktop) = &mut model.desktop {
			desktop.error = Some(error);
		}
	}
}

#[cfg(all(target_arch = "wasm32", feature = "web"))]
mod imp {
	use std::cell::Cell;
	use std::cell::RefCell;

	use js_sys::Reflect;
	use leptoskit_devtools_protocol::Change;
	use leptoskit_devtools_protocol::Command;
	use leptoskit_devtools_protocol::SessionId;
	use leptoskit_devtools_protocol::SessionInfo;
	use leptoskit_devtools_protocol::SessionState;
	use serde::Serialize;
	use serde::de::DeserializeOwned;
	use wasm_bindgen::JsCast;
	use wasm_bindgen::JsValue;
	use wasm_bindgen::closure::Closure;
	use wasm_bindgen_futures::JsFuture;
	use wasm_bindgen_futures::spawn_local;

	use super::PANEL_WAIT_MS;
	use super::READY;
	use super::SESSION;
	use crate::model::Connection;
	use crate::model::HubInfo;
	use crate::store;

	thread_local! {
		static STREAM: RefCell<Option<web_sys::EventSource>> = const { RefCell::new(None) };
		static LOADING: Cell<bool> = const { Cell::new(false) };
		static RELOAD: Cell<bool> = const { Cell::new(false) };
		/// Tries of the stream since it last opened.
		static ATTEMPTS: Cell<u32> = const { Cell::new(0) };
	}

	/// Reads the page's address, loads the sessions, and follows the stream.
	pub fn start() {
		let Some(window) = web_sys::window() else {
			return;
		};
		let search = window.location().search().unwrap_or_default();
		let params = web_sys::UrlSearchParams::new_with_str(&search).ok();
		let embed = params
			.as_ref()
			.and_then(|params| params.get("embed"))
			.is_some_and(|embed| embed == "panel");
		let session = params.and_then(|params| params.get("session"));
		// getTimezoneOffset is minutes behind UTC.
		let offset = -(js_sys::Date::new_0().get_timezone_offset() as i32);
		store::update(|model| {
			model.embed = embed;
			model.wanted = session.map(SessionId::new);
			model.utc_offset_minutes = offset;
		});

		follow();
		spawn_local(load());

		if embed {
			panel(&window);
		}
	}

	/// Sends a command to a session.
	pub fn send(session: &SessionId, command: Command) {
		let url = format!(
			"/api/sessions/{}/commands",
			js_sys::encode_uri_component(session.as_str())
		);
		spawn_local(async move {
			if let Err(error) = post(&url, &command).await {
				store::problem(format!("The command didn't reach the app: {error}"));
			}
		});
	}

	/// Opens an editor link.
	pub fn open(url: &str) {
		if let Some(window) = web_sys::window()
			&& window.location().set_href(url).is_err()
		{
			store::problem("The browser didn't open the editor link.");
		}
	}

	/// Whether this build can copy to the clipboard.
	pub const CAN_COPY: bool = true;

	/// Copies text to the clipboard, then says `done` only once the
	/// browser has written it, or why it couldn't.
	pub fn copy(text: &str, done: String) {
		let Some(window) = web_sys::window() else {
			return;
		};
		let written = window.navigator().clipboard().write_text(text);
		spawn_local(async move {
			if wasm_bindgen_futures::JsFuture::from(written).await.is_ok() {
				store::say(done);
			} else {
				store::say(
					"Couldn't copy: the browser blocked the clipboard. Select the text and copy it yourself.",
				);
			}
		});
	}

	/// Where the browser keeps the theme picked, as the docs site does.
	const THEME_KEY: &str = "lk-theme";

	/// Keeps the theme picked for the next visit.
	pub fn save_theme(theme: &str) {
		if let Some(storage) =
			web_sys::window().and_then(|window| window.local_storage().ok().flatten())
		{
			let _ = storage.set_item(THEME_KEY, theme);
		}
	}

	/// The theme picked on an earlier visit.
	#[must_use]
	pub fn saved_theme() -> Option<String> {
		web_sys::window()
			.and_then(|window| window.local_storage().ok().flatten())
			.and_then(|storage| storage.get_item(THEME_KEY).ok().flatten())
	}

	/// Remembers a setting for later visits.
	pub fn save_setting(key: &str, value: &str) {
		if let Some(storage) =
			web_sys::window().and_then(|window| window.local_storage().ok().flatten())
		{
			let _ = storage.set_item(key, value);
		}
	}

	/// A setting saved on an earlier visit.
	#[must_use]
	pub fn saved_setting(key: &str) -> Option<String> {
		web_sys::window()
			.and_then(|window| window.local_storage().ok().flatten())
			.and_then(|storage| storage.get_item(key).ok().flatten())
	}

	/// Unused in the browser build (which always talks to the page's own origin).
	pub fn reconnect(_address: &str) {}

	/// Reopens the change stream now: the person asked, so the next
	/// scheduled try isn't waited for.
	pub fn retry() {
		ATTEMPTS.set(0);
		store::update(|model| {
			model.retrying = true;
			model.refused = None;
		});
		STREAM.with_borrow_mut(|stream| {
			if let Some(old) = stream.take() {
				old.close();
			}
		});
		follow();
	}

	/// Tries the stream again after a pause that grows with each failed
	/// try: the browser retries a dropped stream itself, but not one the
	/// hub refused with an error status, which closes it.
	fn retry_later() {
		const PAUSES_MS: [i32; 4] = [1_000, 2_000, 5_000, 10_000];
		let attempt = ATTEMPTS.get();
		ATTEMPTS.set(attempt + 1);
		let pause = PAUSES_MS[(attempt as usize).min(PAUSES_MS.len() - 1)];
		let Some(window) = web_sys::window() else {
			return;
		};
		let again = Closure::once_into_js(|| {
			let closed = STREAM.with_borrow(|stream| {
				stream
					.as_ref()
					.is_none_or(|stream| stream.ready_state() == web_sys::EventSource::CLOSED)
			});
			if closed {
				retry_again();
			}
		});
		let _ = window
			.set_timeout_with_callback_and_timeout_and_arguments_0(again.unchecked_ref(), pause);
	}

	/// Reopens a closed stream, keeping the count of tries.
	fn retry_again() {
		STREAM.with_borrow_mut(|stream| {
			if let Some(old) = stream.take() {
				old.close();
			}
		});
		follow();
	}

	/// Unused in the browser build (updates arrive over `EventSource`).
	pub fn refresh_now() {}

	/// Loads every session, once at a time: a load asked for while one runs
	/// runs again after it.
	async fn load() {
		if LOADING.replace(true) {
			RELOAD.set(true);

			return;
		}

		loop {
			RELOAD.set(false);

			match sessions().await {
				Ok((hub, states)) => {
					store::update(|model| {
						model.hub = Some(hub);
						model.load(states);
					});
				}
				Err(error) => store::problem(format!("Couldn't reach the hub: {error}")),
			}

			if !RELOAD.get() {
				break;
			}
		}

		LOADING.set(false);
	}

	async fn sessions() -> Result<(HubInfo, Vec<SessionState>), String> {
		let hub: HubInfo = get("/api/hub").await?;
		let infos: Vec<SessionInfo> = get("/api/sessions").await?;
		let mut states = Vec::with_capacity(infos.len());

		for info in infos {
			let url = format!(
				"/api/sessions/{}",
				js_sys::encode_uri_component(info.id.as_str())
			);
			// A session that ended since the list was read is skipped; the
			// stream reports it closed.
			if let Ok(state) = get::<SessionState>(&url).await {
				states.push(state);
			}
		}

		Ok((hub, states))
	}

	/// Applies every change the hub streams. The browser reconnects a dropped
	/// stream itself; after that, everything is loaded again, because changes
	/// were missed.
	fn follow() {
		let Ok(source) = web_sys::EventSource::new("/api/stream") else {
			store::problem("This browser can't follow the hub's changes.");

			return;
		};

		let opened = Closure::<dyn FnMut()>::new(|| {
			ATTEMPTS.set(0);
			let lost = store::peek(|model| model.connection == Connection::Lost);
			// Focus in the band that is about to hide goes to the shown
			// row, not to the page.
			let in_band = web_sys::window()
				.and_then(|window| window.document())
				.and_then(|document| document.active_element())
				.is_some_and(|element| element.closest("#dt-lost-band").ok().flatten().is_some());
			store::update(|model| {
				model.connection = Connection::Live;
				model.lost_at_ms = None;
				model.retrying = false;
				model.retry_failed_at_ms = None;
				model.refused = None;
				// The band's going moves the panes: the selected row is
				// brought back into sight.
				if lost {
					model.reveal += 1;
				}
			});
			if in_band {
				crate::view::focus_shown_row();
			}
			if lost {
				store::announce("The hub is answering again.");
				spawn_local(load());
			}
		});
		source.set_onopen(Some(opened.as_ref().unchecked_ref()));
		opened.forget();

		let failed = Closure::<dyn FnMut()>::new(|| {
			let was = store::peek(|model| model.connection == Connection::Live);
			let first = store::peek(|model| model.connection == Connection::Connecting);
			let retried = store::peek(|model| model.retrying);
			let now = js_sys::Date::now() as u64;
			store::update(|model| {
				model.connection = Connection::Lost;
				if was {
					model.lost_at_ms = Some(now);
					model.reveal += 1;
				}
				if retried {
					model.retrying = false;
					model.retry_failed_at_ms = Some(now);
				}
			});
			if retried {
				store::announce("Still not answering. DevTools keeps trying.");
			}

			// Said once, when it happens; the band under the views keeps
			// saying it on screen.
			// The band's own words, its time included.
			if was {
				let at = store::peek(|model| crate::view::clock(model, now));
				store::announce(format!(
					"The hub stopped answering at {at}. What shows is from then, and nothing reaches the app until it's back."
				));
			} else if first {
				store::announce(
					"The hub isn't sending changes. What shows is from when this page loaded, and nothing reaches the app until it answers.",
				);
			}

			let closed = STREAM.with_borrow(|stream| {
				stream
					.as_ref()
					.is_some_and(|stream| stream.ready_state() == web_sys::EventSource::CLOSED)
			});
			if closed {
				retry_later();
			}
		});
		source.set_onerror(Some(failed.as_ref().unchecked_ref()));
		failed.forget();

		let message =
			Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
				let Some(data) = event.data().as_string() else {
					return;
				};
				// A change this interface doesn't know comes from a newer hub;
				// the rest of the stream still applies.
				let Ok(change) = serde_json::from_str::<Change>(&data) else {
					return;
				};
				let now = js_sys::Date::now() as u64;
				if store::receive(change, now) {
					spawn_local(load());
				}
			});
		source.set_onmessage(Some(message.as_ref().unchecked_ref()));
		message.forget();

		STREAM.with_borrow_mut(|stream| *stream = Some(source));
	}

	/// The panel contract: see the module documentation.
	fn panel(window: &web_sys::Window) {
		let named =
			Closure::<dyn FnMut(web_sys::MessageEvent)>::new(|event: web_sys::MessageEvent| {
				let parent = web_sys::window().and_then(|window| window.parent().ok().flatten());
				let from_parent = match (event.source(), parent) {
					(Some(source), Some(parent)) => js_sys::Object::is(&source, &parent),
					_ => false,
				};

				if !from_parent {
					return;
				}

				let data = event.data();
				let field = |name: &str| {
					Reflect::get(&data, &JsValue::from_str(name))
						.ok()
						.and_then(|value| value.as_string())
				};

				if field("type").as_deref() == Some(SESSION)
					&& let Some(session) = field("session")
				{
					store::show(&SessionId::new(session));
				}
			});
		let _ = window.add_event_listener_with_callback("message", named.as_ref().unchecked_ref());
		named.forget();

		if let Ok(Some(parent)) = window.parent() {
			let ready = js_sys::Object::new();
			let _ = Reflect::set(&ready, &"type".into(), &READY.into());
			let _ = parent.post_message(&ready, "*");
		}

		let waited = Closure::once(|| store::update(|model| model.stop_waiting()));
		let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
			waited.as_ref().unchecked_ref(),
			PANEL_WAIT_MS,
		);
		waited.forget();
	}

	/// Asks for something, and reads the JSON it answers.
	pub async fn get<T: DeserializeOwned>(url: &str) -> Result<T, String> {
		let window = web_sys::window().ok_or("there is no window")?;
		let text = finish(JsFuture::from(window.fetch_with_str(url)).await).await?;
		serde_json::from_str(&text).map_err(|error| error.to_string())
	}

	/// Sends something as JSON.
	pub async fn post<T: Serialize>(url: &str, body: &T) -> Result<(), String> {
		let window = web_sys::window().ok_or("there is no window")?;
		let headers = web_sys::Headers::new().map_err(describe)?;
		headers
			.set("Content-Type", "application/json")
			.map_err(describe)?;
		let init = web_sys::RequestInit::new();
		init.set_method("POST");
		init.set_headers(&headers);
		let body = serde_json::to_string(body).map_err(|error| error.to_string())?;
		init.set_body(&JsValue::from_str(&body));

		let request = web_sys::Request::new_with_str_and_init(url, &init).map_err(describe)?;
		finish(JsFuture::from(window.fetch_with_request(&request)).await)
			.await
			.map(drop)
	}

	/// The body of a finished fetch, or the hub's error.
	async fn finish(response: Result<JsValue, JsValue>) -> Result<String, String> {
		let response: web_sys::Response =
			response.map_err(describe)?.dyn_into().map_err(describe)?;
		let text = JsFuture::from(response.text().map_err(describe)?)
			.await
			.map_err(describe)?
			.as_string()
			.unwrap_or_default();

		if response.ok() {
			return Ok(text);
		}

		// The hub answers API errors as `{"error": "..."}`.
		let message = serde_json::from_str::<serde_json::Value>(&text)
			.ok()
			.and_then(|json| json["error"].as_str().map(str::to_owned))
			.unwrap_or(text);
		Err(format!("{} ({})", message.trim(), response.status()))
	}

	fn describe(error: JsValue) -> String {
		error
			.dyn_ref::<js_sys::Error>()
			.map(|error| String::from(error.message()))
			.or_else(|| error.as_string())
			.unwrap_or_else(|| "the browser refused the request".to_owned())
	}
}

#[cfg(all(target_arch = "wasm32", feature = "native", not(feature = "web")))]
mod imp {
	use std::cell::Cell;
	use std::collections::BTreeSet;
	use std::time::Duration;

	use leptoskit_bridge::Error as BridgeError;
	use leptoskit_devtools_protocol::Change;
	use leptoskit_devtools_protocol::Command;
	use leptoskit_devtools_protocol::SessionId;
	use leptoskit_plugin_http::Header;
	use leptoskit_plugin_http::Method;
	use leptoskit_plugin_http::guest::HttpClient;
	use leptoskit_plugin_store::Change as StoreChange;
	use leptoskit_plugin_store::Save;
	use leptoskit_plugin_store::Value as StoreValue;
	use leptoskit_plugin_store::guest::Store;

	use super::native;
	use super::native::HttpMethod;
	use super::native::HttpRequest;
	use super::native::HttpResponse;
	use crate::store;

	thread_local! {
		static GENERATION: Cell<u64> = const { Cell::new(0) };
		static POLLING: Cell<bool> = const { Cell::new(false) };
		static REPOLL: Cell<bool> = const { Cell::new(false) };
	}

	enum Visibility {
		Tracked,
		Untracked,
		Stopped,
	}

	/// Restores the last remembered hub address (if any) and starts polling.
	pub fn start() {
		let generation = next_generation();
		leptoskit::guest::spawn(async move {
			if let Some(saved) = load_saved_address().await
				&& let Ok(normalized) = native::parse_hub_address(&saved)
			{
				store::update(|model| {
					if let Some(desktop) = &mut model.desktop {
						desktop.address = normalized.clone();
						desktop.draft = normalized;
					}
				});
			}

			run_poll_loop(generation).await;
		});
	}

	/// Persists `address` and restarts the poll loop against it immediately.
	pub fn reconnect(address: &str) {
		let address = address.to_owned();
		let generation = next_generation();
		leptoskit::guest::spawn(async move {
			save_address(&address).await;
			run_poll_loop(generation).await;
		});
	}

	/// Restarts polling against the current hub address immediately.
	pub fn retry() {
		let generation = next_generation();
		leptoskit::guest::spawn(async move {
			run_poll_loop(generation).await;
		});
	}

	/// Schedules a single immediate poll, coalesced with any in-flight poll.
	pub fn refresh_now() {
		let generation = GENERATION.get();
		leptoskit::guest::spawn(async move {
			poll_once(generation).await;
		});
	}

	/// Sends a command to a session over `POST /api/sessions/{id}/commands`.
	pub fn send(session: &SessionId, command: Command) {
		let Some(base) = store::peek(|model| {
			model
				.desktop
				.as_ref()
				.map(|desktop| desktop.address.clone())
		}) else {
			return;
		};
		let session = session.clone();

		let request = match native::send_command_request(&base, &session, &command) {
			Ok(request) => request,
			Err(error) => {
				store::problem(format!("Couldn't prepare the command: {error}"));

				return;
			}
		};

		leptoskit::guest::spawn(async move {
			match execute_http(request)
				.await
				.and_then(|response| native::check_empty_response(&response))
			{
				Ok(()) => {
					store::update(|model| {
						let _ = model.apply(
							Change::Command {
								session: session.clone(),
								command: command.clone(),
							},
							0,
						);
					});
					poll_once(GENERATION.get()).await;
				}
				Err(error) => store::problem(format!("The command didn't reach the app: {error}")),
			}
		});
	}

	/// The desktop app has no clipboard plugin yet.
	pub const CAN_COPY: bool = false;

	/// Unused: the desktop app offers no Copy.
	pub fn copy(_text: &str, _done: String) {}

	/// The desktop app follows the system's theme between runs.
	pub fn save_theme(_theme: &str) {}

	/// The desktop app keeps no theme between runs.
	#[must_use]
	pub fn saved_theme() -> Option<String> {
		None
	}

	/// The desktop app keeps no settings between runs.
	pub fn save_setting(_key: &str, _value: &str) {}

	/// The desktop app keeps no settings between runs.
	#[must_use]
	pub fn saved_setting(_key: &str) -> Option<String> {
		None
	}

	/// Editor URI schemes (`vscode://`) are not opened through `linking`, which
	/// intentionally allows only `http(s)`, `mailto`, `tel`, and `sms`.
	pub fn open(url: &str) {
		store::problem(format!(
			"Opening editor links isn't supported from the desktop app yet: {url}"
		));
	}

	fn next_generation() -> u64 {
		let next = GENERATION.get().wrapping_add(1);
		GENERATION.set(next);
		next
	}

	async fn run_poll_loop(generation: u64) {
		loop {
			if GENERATION.get() != generation {
				return;
			}

			poll_once(generation).await;

			if GENERATION.get() != generation {
				return;
			}

			let delay = match wait_until_visible(generation).await {
				Visibility::Tracked => Duration::from_millis(native::POLL_VISIBLE_MS),
				Visibility::Untracked => Duration::from_millis(native::POLL_UNTRACKED_MS),
				Visibility::Stopped => return,
			};

			if leptoskit_bridge::guest::sleep(delay).await.is_err() {
				return;
			}
		}
	}

	async fn wait_until_visible(generation: u64) -> Visibility {
		match leptoskit_bridge::guest::app_state().await {
			Ok(mut state) => {
				while !state.is_visible() {
					match leptoskit_bridge::guest::app_state_change(state).await {
						Ok(next) => state = next,
						Err(_) => return Visibility::Untracked,
					}

					if GENERATION.get() != generation {
						return Visibility::Stopped;
					}
				}

				Visibility::Tracked
			}
			Err(_) => Visibility::Untracked,
		}
	}

	async fn poll_once(generation: u64) {
		if POLLING.replace(true) {
			REPOLL.set(true);

			return;
		}

		loop {
			REPOLL.set(false);

			if GENERATION.get() != generation {
				break;
			}

			let snapshot = store::peek(|model| {
				let base = model.desktop.as_ref()?.address.clone();
				let known: BTreeSet<SessionId> = model.sessions.keys().cloned().collect();
				Some((
					base,
					model.hub.clone(),
					model.current.clone(),
					model.wanted.clone(),
					known,
				))
			});

			let Some((base, cached_hub, current, wanted, known)) = snapshot else {
				break;
			};

			let result = native::poll_hub(
				&base,
				cached_hub,
				current.as_ref(),
				wanted.as_ref(),
				&known,
				execute_http,
			)
			.await;

			if GENERATION.get() != generation {
				break;
			}

			match result {
				Ok(poll) => {
					// Avoid rewriting the signal when nothing changed so typing
					// in inputs or scrolling isn't disturbed every poll.
					store::update_if_changed(|model| native::apply_poll_success(model, poll));
				}
				Err(error) => {
					store::update_if_changed(|model| native::apply_poll_error(model, error));
				}
			}

			if !REPOLL.get() {
				break;
			}
		}

		POLLING.set(false);
	}

	async fn execute_http(request: HttpRequest) -> Result<HttpResponse, String> {
		let client = HttpClient::connect()
			.map_err(|error| format!("The HTTP plugin isn't available: {error}"))?;

		let method = match request.method {
			HttpMethod::Get => Method::Get,
			HttpMethod::Post => Method::Post,
		};

		let headers = request
			.headers
			.into_iter()
			.map(|(name, value)| Header {
				name,
				value: value.into_bytes(),
			})
			.collect();
		let response = client
			.execute(leptoskit_plugin_http::Request {
				method,
				url: request.url,
				headers,
				body: request.body,
			})
			.await
			.map_err(describe_http_error)?;
		Ok(HttpResponse {
			status: response.status,
			body: response.body,
		})
	}

	fn describe_http_error(error: BridgeError) -> String {
		match error {
			BridgeError::PermissionDenied => {
				"That hub origin isn't allowed in devtools/leptoskit.toml ([native.plugin-options.http])."
					.to_owned()
			}
			BridgeError::Unavailable => "The HTTP plugin isn't available on this host.".to_owned(),
			BridgeError::Cancelled => "The request was cancelled.".to_owned(),
			BridgeError::Native => "No hub answered at that address.".to_owned(),
			other => format!("Couldn't reach the hub: {other}"),
		}
	}

	async fn load_saved_address() -> Option<String> {
		let store = Store::new().ok()?;

		match store.get(native::ADDRESS_STORE_KEY).await.ok()?? {
			StoreValue::String(address) => Some(address),
			_ => None,
		}
	}

	async fn save_address(address: &str) {
		let Ok(store) = Store::new() else {
			return;
		};
		let _ = store
			.apply(
				&[StoreChange::Set(
					native::ADDRESS_STORE_KEY.to_owned(),
					StoreValue::String(address.to_owned()),
				)],
				Save::Commit,
			)
			.await;
	}
}

#[cfg(not(all(target_arch = "wasm32", any(feature = "web", feature = "native"))))]
mod imp {
	use std::cell::Cell;
	use std::cell::RefCell;

	use leptoskit_devtools_protocol::Command;
	use leptoskit_devtools_protocol::SessionId;

	thread_local! {
		static SENT: RefCell<Vec<(SessionId, Command)>> = const { RefCell::new(Vec::new()) };
		static OPENED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
		static COPIED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
		static RECONNECTED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
		static RETRIES: Cell<usize> = const { Cell::new(0) };
	}

	/// Records a command.
	pub fn send(session: &SessionId, command: Command) {
		SENT.with_borrow_mut(|sent| sent.push((session.clone(), command)));
	}

	/// Records an editor link.
	pub fn open(url: &str) {
		OPENED.with_borrow_mut(|opened| opened.push(url.to_owned()));
	}

	/// The host test stub copies, so tests see Copy.
	pub const CAN_COPY: bool = true;

	/// Records copied text, and says so as the browser would.
	pub fn copy(text: &str, done: String) {
		COPIED.with_borrow_mut(|copied| copied.push(text.to_owned()));
		crate::store::say(done);
	}

	/// No storage on the host test stub.
	pub fn save_theme(_theme: &str) {}

	/// No storage on the host test stub.
	#[must_use]
	pub fn saved_theme() -> Option<String> {
		None
	}

	/// No storage on the host test stub.
	pub fn save_setting(_key: &str, _value: &str) {}

	/// No storage on the host test stub.
	#[must_use]
	pub fn saved_setting(_key: &str) -> Option<String> {
		None
	}

	/// The text copied since the last call.
	#[must_use]
	pub fn take_copied() -> Vec<String> {
		COPIED.with_borrow_mut(std::mem::take)
	}

	/// Records a desktop hub reconnect request.
	pub fn reconnect(address: &str) {
		RECONNECTED.with_borrow_mut(|reconnected| reconnected.push(address.to_owned()));
	}

	/// Records a desktop retry request.
	pub fn retry() {
		RETRIES.set(RETRIES.get() + 1);
	}

	/// No-op on the host test stub.
	pub fn refresh_now() {}

	/// The commands sent since the last call.
	#[must_use]
	pub fn take_sent() -> Vec<(SessionId, Command)> {
		SENT.with_borrow_mut(std::mem::take)
	}

	/// The editor links opened since the last call.
	#[must_use]
	pub fn take_opened() -> Vec<String> {
		OPENED.with_borrow_mut(std::mem::take)
	}

	/// The hub addresses reconnected to since the last call.
	#[must_use]
	pub fn take_reconnected() -> Vec<String> {
		RECONNECTED.with_borrow_mut(std::mem::take)
	}

	/// How many retry requests happened since the last call.
	#[must_use]
	pub fn take_retries() -> usize {
		RETRIES.replace(0)
	}
}
