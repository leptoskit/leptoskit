//! The review's own page, and what it and the agent ask of it.
//!
//! Everything is behind the review's token, which is in the link and the QR
//! code. Opening the link trades it for a cookie, so it doesn't stay in the
//! address bar. The agent has a key of its own, so the room knows who said
//! what, and only the reviewer can approve.
//!
//! The public address of a review that is shared through `LeptosKit` Cloud also
//! works without the token: it sends people there to sign in, and [`enter`]
//! asks the cloud whether to let them in.

use std::convert::Infallible;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::Path as AxumPath;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::Method;
use axum::http::StatusCode;
use axum::http::Uri;
use axum::http::header;
use axum::response::IntoResponse;
use axum::response::Redirect;
use axum::response::Response;
use axum::response::sse::Event as SseEvent;
use axum::response::sse::KeepAlive;
use axum::response::sse::Sse;
use axum::routing::get;
use axum::routing::post;
use leptoskit_codepush::dev::token_matches;
use leptoskit_review::Action;
use leptoskit_review::Ask;
use leptoskit_review::By;
use leptoskit_review::Entry;
use leptoskit_review::Links;
use leptoskit_review::Live;
use leptoskit_review::Opening;
use leptoskit_review::Refused;
use leptoskit_review::Room;
use leptoskit_review::Side;
use leptoskit_review::Update;
use serde::Deserialize;
use tokio::sync::Semaphore;
use tokio::sync::broadcast;
use tokio::sync::mpsc;
use tokio::sync::watch;

use leptoskit_cloud::reviews::ENTRY_PATH;

use super::address::Addresses;
use super::phone::Guests;
use super::report;
use crate::cloud::Door;
use crate::cloud::client::Rejected;
use crate::devtools::sessions::Sessions;
use crate::devtools::sessions::now_ms;
use crate::devtools::ui::Sources;

/// How many updates a slow page can fall behind before it starts over.
const BACKLOG: usize = 256;

/// The longest the agent waits for something to happen in one request.
const LONGEST_WAIT: Duration = Duration::from_secs(600);

/// One running version of the app.
pub(super) struct Served {
	/// The copies of it that report what they show.
	pub(super) sessions: Arc<Sessions>,
	/// Where it answers, once it does.
	address: Mutex<Option<SocketAddr>>,
	/// Where it serves its guests for phones, once it does.
	guests: watch::Sender<Option<Guests>>,
}

impl Served {
	fn new() -> Self {
		Self {
			sessions: Sessions::new(
				crate::devtools::sessions::POLL,
				crate::devtools::sessions::EXPIRY,
			),
			address: Mutex::new(None),
			guests: watch::Sender::new(None),
		}
	}

	/// Where it answers, once it does.
	pub(super) fn address(&self) -> Option<SocketAddr> {
		*lock(&self.address)
	}

	/// Notes where it answers.
	pub(super) fn answers_at(&self, address: SocketAddr) {
		*lock(&self.address) = Some(address);
	}

	/// Where it serves its guests for phones. Waits until it does.
	pub(super) async fn guests(&self) -> Guests {
		let mut guests = self.guests.subscribe();
		let guests = guests
			.wait_for(Option::is_some)
			.await
			.expect("the sender is in `self`");
		guests.clone().expect("waited for some")
	}

	/// Notes where it serves its guests.
	pub(super) fn has_guests(&self, guests: Guests) {
		self.guests.send_replace(Some(guests));
	}
}

/// What the servers, the builds, and the agent share.
pub(super) struct Shared {
	/// What the link carries.
	pub(super) token: String,
	/// What the agent carries.
	agent_key: String,
	/// The cookie's name. It has the port in it, since a browser sends one
	/// host's cookies to every port.
	pub(super) cookie: String,
	links: Links,
	/// Every way to reach the review.
	pub(super) addresses: Addresses,
	before: Served,
	after: Served,
	room: Mutex<Room>,
	/// Where the room's entries are kept.
	log: PathBuf,
	live: Mutex<Live>,
	updates: broadcast::Sender<Update>,
	/// The version the room shows, for the phones that follow it.
	shown: watch::Sender<Side>,
	/// What the task that follows the apps has to know.
	asks: mpsc::UnboundedSender<Ask>,
	/// Where the tour's pictures are.
	media: Mutex<PathBuf>,
	interface: Sources,
	/// How many entries are checked at once. Anyone who has the address can
	/// send some.
	entering: Semaphore,
}

/// What a review starts with.
pub(super) struct Start {
	/// What the link carries.
	pub(super) token: String,
	/// What the agent carries.
	pub(super) agent_key: String,
	/// Every way to reach the review.
	pub(super) addresses: Addresses,
	/// What to open, and to scan.
	pub(super) links: Links,
	/// The room, with what was said before a restart.
	pub(super) room: Room,
	/// Where the room's entries are kept.
	pub(super) log: PathBuf,
	/// Where the tour's pictures are.
	pub(super) media: PathBuf,
	/// Where the page comes from.
	pub(super) interface: Sources,
}

impl Shared {
	/// The state, and what the task that follows the apps listens to.
	pub(super) fn new(start: Start) -> (Arc<Self>, mpsc::UnboundedReceiver<Ask>) {
		let (updates, _) = broadcast::channel(BACKLOG);
		let (asks, asked) = mpsc::unbounded_channel();
		let shown = watch::Sender::new(start.room.side());
		let shared = Self {
			token: start.token,
			agent_key: start.agent_key,
			cookie: format!("leptoskit_review_{}", start.addresses.page.port()),
			links: start.links,
			addresses: start.addresses,
			before: Served::new(),
			after: Served::new(),
			room: Mutex::new(start.room),
			log: start.log,
			live: Mutex::new(Live {
				outline: true,
				in_step: true,
				..Live::default()
			}),
			updates,
			shown,
			asks,
			media: Mutex::new(start.media),
			interface: start.interface,
			entering: Semaphore::new(2),
		};
		(Arc::new(shared), asked)
	}

	/// One running version.
	pub(super) fn served(&self, side: Side) -> &Served {
		match side {
			Side::Before => &self.before,
			Side::After => &self.after,
		}
	}

	/// The room.
	pub(super) fn room(&self) -> MutexGuard<'_, Room> {
		lock(&self.room)
	}

	/// The version the room shows, now and from here on.
	pub(super) fn shown(&self) -> watch::Receiver<Side> {
		self.shown.subscribe()
	}

	/// What is going on right now.
	pub(super) fn live(&self) -> Live {
		lock(&self.live).clone()
	}

	/// Does something in the room, keeps it, and tells everybody.
	pub(super) fn act(&self, by: By, action: Action) -> Result<Entry, Refused> {
		let entry = {
			let mut room = self.room();
			let entry = room.act(by, now_ms(), action)?.clone();
			// Written and sent while the room is held, so both have the
			// entries in order.
			self.keep(&entry);
			let _ = self.updates.send(Update::Entry {
				entry: Box::new(entry.clone()),
			});
			let side = room.side();
			self.shown
				.send_if_modified(|shown| std::mem::replace(shown, side) != side);
			entry
		};
		let _ = self.asks.send(Ask::Act {
			action: entry.action.clone(),
		});
		Ok(entry)
	}

	fn keep(&self, entry: &Entry) {
		let written = serde_json::to_string(entry)
			.map_err(std::io::Error::from)
			.and_then(|line| {
				let mut log = std::fs::OpenOptions::new()
					.create(true)
					.append(true)
					.open(&self.log)?;
				writeln!(log, "{line}")
			});

		if let Err(error) = written {
			crate::ui::warning(format_args!(
				"couldn't write the review to {}: {error}",
				self.log.display()
			));
		}
	}

	/// Replaces what is going on, and tells everybody when it changed.
	pub(super) fn show(&self, live: &Live) {
		let mut current = lock(&self.live);

		if *current != *live {
			current.clone_from(live);
			let _ = self.updates.send(Update::Live {
				live: Box::new(live.clone()),
			});
		}
	}

	/// Sets where the tour's pictures are.
	pub(super) fn media_in(&self, dir: PathBuf) {
		*lock(&self.media) = dir;
	}

	/// Who sent a request, or nobody we know.
	pub(super) fn who(&self, headers: &HeaderMap) -> Option<By> {
		let bearer = headers
			.get(header::AUTHORIZATION)
			.and_then(|value| value.to_str().ok())
			.and_then(|value| value.strip_prefix("Bearer "));

		if let Some(key) = bearer {
			return token_matches(key, &self.agent_key).then_some(By::Agent);
		}

		cookies(headers)
			.any(|(name, value)| name == self.cookie && token_matches(value, &self.token))
			.then_some(By::Reviewer)
	}

	/// Where people sign in for the public address a request came to, and the
	/// name of the review there.
	fn door(&self, headers: &HeaderMap) -> Option<(&Door, &str)> {
		let public = self.addresses.public(headers)?;
		Some((public.door.as_ref()?, public.label()))
	}

	/// The answer for a browser that isn't in yet: the way in, when it can sign
	/// in for one.
	pub(super) fn turn_away(&self, headers: &HeaderMap, version: Option<Side>) -> Response {
		let is_page = headers
			.get_all(header::ACCEPT)
			.iter()
			.filter_map(|accept| accept.to_str().ok())
			.any(|accept| accept.contains("text/html"));
		self.door(headers)
			.filter(|_| is_page)
			.and_then(|(door, label)| door.address(label, version.map(Side::name)).ok())
			.map_or_else(refuse, |address| Redirect::to(&address).into_response())
	}

	/// The header that lets the browser that sent a request in.
	pub(super) fn let_in(&self, headers: &HeaderMap) -> String {
		// The versions of a shared review are on hosts of their own, and may
		// be other sites to the browser. It then keeps a cookie in a frame
		// only when it is partitioned.
		let kind = if self.addresses.is_secure(headers) {
			"SameSite=None; Secure; Partitioned"
		} else {
			"SameSite=Lax"
		};
		format!(
			"{}={}; Path=/; HttpOnly; {kind}; Max-Age=604800",
			self.cookie, self.token
		)
	}
}

/// Locks a value nobody can leave half changed.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Every cookie a request carries.
pub(super) fn cookies(headers: &HeaderMap) -> impl Iterator<Item = (&str, &str)> {
	headers
		.get_all(header::COOKIE)
		.iter()
		.filter_map(|value| value.to_str().ok())
		.flat_map(|value| value.split(';'))
		.filter_map(|cookie| cookie.trim().split_once('='))
}

/// The review's page and API.
pub(super) fn router(shared: Arc<Shared>) -> Router {
	Router::new()
		.route("/r/{token}", get(join))
		.route(&format!("{ENTRY_PATH}/{{entry}}"), get(enter))
		.route("/before", get(alone))
		.route("/after", get(alone))
		.route("/code.svg", get(public_code))
		.route("/r/{token}/{side}", get(join_app))
		.route("/api/review", get(opening))
		.route("/api/review/ask", post(ask))
		.route("/api/review/stream", get(stream))
		.route("/api/review/wait", get(wait))
		.route("/api/review/status", get(status))
		.route("/api/review/plan", post(plan))
		.route("/api/review/media/{stop}/{index}", get(media))
		.route("/api/review/qr/{what}", get(qr))
		.fallback(interface)
		.with_state(shared)
}

/// Trades the token in a link for the cookie.
async fn join(
	State(shared): State<Arc<Shared>>,
	AxumPath(token): AxumPath<String>,
	headers: HeaderMap,
) -> Response {
	if !token_matches(&token, &shared.token) {
		return refuse();
	}

	(
		[(header::SET_COOKIE, shared.let_in(&headers))],
		Redirect::to("/review"),
	)
		.into_response()
}

#[derive(Deserialize)]
struct Wanted {
	/// The version to open by itself.
	version: Option<Side>,
}

/// Lets in someone who comes from LeptosKit Cloud, when it says they may.
async fn enter(
	State(shared): State<Arc<Shared>>,
	AxumPath(entry): AxumPath<String>,
	Query(wanted): Query<Wanted>,
	headers: HeaderMap,
) -> Response {
	// Nothing is asked of the cloud before it looks like an entry.
	let is_entry = entry.len() <= 4096 && entry.split('.').count() == 3;
	let Some((door, label)) = shared.door(&headers).filter(|_| is_entry) else {
		return refuse();
	};
	let _turn = shared.entering.acquire().await;
	let answer = tokio::task::spawn_blocking({
		let (door, label) = (door.clone(), label.to_owned());
		move || door.admit(&label, entry)
	})
	.await;

	match answer {
		Ok(Ok(reviewer)) => {
			let who = reviewer.email.as_deref().unwrap_or("Someone you let in");
			anstream::println!("{who} opened the review.");
			let to = wanted
				.version
				.map_or("/review".to_owned(), |side| format!("/{}", side.name()));
			(
				[(header::SET_COOKIE, shared.let_in(&headers))],
				Redirect::to(&to),
			)
				.into_response()
		}
		Ok(Err(error)) if !is_refusal(&error) => {
			crate::ui::warning(format_args!(
				"couldn't ask LeptosKit Cloud who wants to open the review: {error:#}"
			));
			super::page::notice(
				StatusCode::BAD_GATEWAY,
				"LeptosKit Cloud didn't answer",
				"The review couldn't check who you are. <a href=\"/\">Try again</a> in a moment.",
				false,
			)
		}
		Ok(Err(_)) | Err(_) => super::page::notice(
			StatusCode::FORBIDDEN,
			"This review isn't open to you",
			&format!(
				"It is open to the person who shares it{}. If that is you, <a href=\"/\">try \
				 again</a>.",
				if door.project().is_some() {
					", and to everyone who may deploy its project"
				} else {
					""
				}
			),
			false,
		),
	}
}

/// Whether the cloud answered, and said no.
fn is_refusal(error: &anyhow::Error) -> bool {
	error
		.downcast_ref::<Rejected>()
		.is_some_and(|rejected| rejected.code == "not_invited")
}

/// Opens one version by itself, for someone who is in already.
async fn alone(State(shared): State<Arc<Shared>>, headers: HeaderMap, uri: Uri) -> Response {
	let side = if uri.path() == "/before" {
		Side::Before
	} else {
		Side::After
	};

	if shared.who(&headers).is_none() {
		return shared.turn_away(&headers, Some(side));
	}

	match shared.addresses.frames(&headers, &shared.token) {
		Some(frames) => Redirect::to(&format!("{}/", frames.of(side))).into_response(),
		None => StatusCode::BAD_REQUEST.into_response(),
	}
}

/// The review's public address as a code to scan. It has no token in it, so
/// it can stand where anyone sees it, such as a pull request.
async fn public_code(State(shared): State<Arc<Shared>>) -> Response {
	let code = shared
		.addresses
		.public
		.as_ref()
		.filter(|public| public.door.is_some())
		.and_then(|public| super::page::code(&public.page));

	match code {
		Some(code) => (
			[
				(header::CONTENT_TYPE, "image/svg+xml"),
				(header::CACHE_CONTROL, "public, max-age=3600"),
			],
			code,
		)
			.into_response(),
		None => StatusCode::NOT_FOUND.into_response(),
	}
}

/// Opens one version by itself.
async fn join_app(
	State(shared): State<Arc<Shared>>,
	AxumPath((token, side)): AxumPath<(String, String)>,
	headers: HeaderMap,
) -> Response {
	let side = Side::ALL.into_iter().find(|known| known.name() == side);
	let (Some(side), true) = (side, token_matches(&token, &shared.token)) else {
		return refuse();
	};
	let Some(frames) = shared.addresses.frames(&headers, &token) else {
		return StatusCode::BAD_REQUEST.into_response();
	};
	Redirect::to(&format!("{}/", frames.of(side))).into_response()
}

pub(super) fn refuse() -> Response {
	super::page::notice(
		StatusCode::FORBIDDEN,
		"This isn't open to you yet",
		"Open the link that <code>lk review</code> printed, or scan its code.",
		false,
	)
}

/// An answer the page can show.
struct Refusal(StatusCode, String);

impl IntoResponse for Refusal {
	fn into_response(self) -> Response {
		(self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
	}
}

impl From<Refused> for Refusal {
	fn from(refused: Refused) -> Self {
		let status = match refused {
			Refused::NotYours(_) => StatusCode::FORBIDDEN,
			_ => StatusCode::UNPROCESSABLE_ENTITY,
		};
		Self(status, refused.to_string())
	}
}

/// Who is asking, or an answer for somebody who can't.
fn known(shared: &Shared, headers: &HeaderMap) -> Result<By, Refusal> {
	shared.who(headers).ok_or_else(|| {
		Refusal(
			StatusCode::FORBIDDEN,
			"open the review's link first".to_owned(),
		)
	})
}

/// Who is asking to change something. A page on another port of this host has
/// the reviewer's cookie too, and the app under review is one, so a browser
/// has to be on the review's own page.
fn known_page(shared: &Shared, headers: &HeaderMap) -> Result<By, Refusal> {
	let by = known(shared, headers)?;
	let origin = headers
		.get(header::ORIGIN)
		.map(|origin| origin.to_str().unwrap_or_default());

	if let Some(origin) = origin
		&& shared.addresses.page(headers).as_deref() != Some(origin)
	{
		return Err(Refusal(
			StatusCode::FORBIDDEN,
			"that page isn't the review's".to_owned(),
		));
	}

	Ok(by)
}

async fn opening(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
) -> Result<Json<Opening>, Refusal> {
	known(&shared, &headers)?;
	let mut links = shared.links.clone();
	links.frames = shared
		.addresses
		.frames(&headers, &shared.token)
		.unwrap_or_default();
	let opening = Opening {
		room: shared.room().clone(),
		live: shared.live(),
		links,
	};
	Ok(Json(opening))
}

async fn ask(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	Json(ask): Json<Ask>,
) -> Result<Json<Option<Entry>>, Refusal> {
	let by = known_page(&shared, &headers)?;

	match ask {
		Ask::Act { action } => Ok(Json(Some(shared.act(by, action)?))),
		ask => {
			let _ = shared.asks.send(ask);
			Ok(Json(None))
		}
	}
}

#[derive(Deserialize)]
struct Plan {
	/// The tour, as TOML or JSON.
	text: String,
	/// The directory its pictures are in.
	#[serde(default)]
	dir: Option<PathBuf>,
}

/// Takes a new tour from the agent.
async fn plan(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	Json(plan): Json<Plan>,
) -> Result<Json<Entry>, Refusal> {
	let by = known_page(&shared, &headers)?;

	if by != By::Agent {
		return Err(Refused::NotYours("the agent writes the tour").into());
	}

	let review = super::tour::parse(&plan.text)
		.map_err(|error| Refusal(StatusCode::UNPROCESSABLE_ENTITY, format!("{error:#}")))?;
	let change = shared
		.room()
		.review()
		.map(|review| review.change.clone())
		.unwrap_or_default();

	if let Some(dir) = plan.dir {
		shared.media_in(dir);
	}

	let entry = shared.act(
		by,
		Action::Plan {
			review: Box::new(super::tour::about(review, &change)),
		},
	)?;
	Ok(Json(entry))
}

#[derive(Deserialize)]
struct Since {
	#[serde(default)]
	after: u64,
	/// How many seconds to wait.
	#[serde(default)]
	seconds: Option<u64>,
	/// Whether moving around counts as something happening.
	#[serde(default)]
	every_step: bool,
}

/// Everything after an entry, then every update as it happens.
async fn stream(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	Query(query): Query<Since>,
) -> Result<Sse<impl futures::Stream<Item = Result<SseEvent, Infallible>>>, Refusal> {
	known(&shared, &headers)?;
	let (missed, updates) = {
		let room = shared.room();
		// Subscribed while the room is held: an entry is either in what was
		// missed or in the updates, never in neither.
		let updates = shared.updates.subscribe();
		(room.since(query.after).to_vec(), updates)
	};
	let first = missed
		.into_iter()
		.map(|entry| Update::Entry {
			entry: Box::new(entry),
		})
		.chain([Update::Live {
			live: Box::new(shared.live()),
		}]);
	let rest = futures::stream::unfold(updates, |mut updates| async move {
		// A page that fell behind starts over, which the end of the stream
		// makes it do.
		let update = updates.recv().await.ok()?;
		Some((update, updates))
	});
	let updates = futures::StreamExt::chain(futures::stream::iter(first), rest);
	let events = futures::StreamExt::map(updates, |update| {
		Ok(SseEvent::default().json_data(&update).unwrap_or_default())
	});
	Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

/// Answers with what the reviewer did after an entry, waiting until they do
/// something the agent should know about.
async fn wait(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	Query(query): Query<Since>,
) -> Result<Json<Vec<Entry>>, Refusal> {
	known(&shared, &headers)?;
	let mut updates = shared.updates.subscribe();
	let wait = Duration::from_secs(query.seconds.unwrap_or(0)).min(LONGEST_WAIT);
	let deadline = tokio::time::Instant::now() + wait;

	loop {
		let news = shared.room().since(query.after).to_vec();

		if news
			.iter()
			.any(|entry| report::is_news(entry, query.every_step))
		{
			return Ok(Json(news));
		}

		// Only the time matters: whatever woke this, the room is read again.
		if tokio::time::timeout_at(deadline, updates.recv())
			.await
			.is_err()
		{
			return Ok(Json(Vec::new()));
		}
	}
}

/// Where the review stands, in words.
async fn status(State(shared): State<Arc<Shared>>, headers: HeaderMap) -> Result<String, Refusal> {
	known(&shared, &headers)?;
	let live = shared.live();
	let room = shared.room();
	Ok(report::status(&room, &live, &shared.links))
}

/// One of the tour's pictures or videos.
async fn media(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	AxumPath((stop, index)): AxumPath<(String, usize)>,
) -> Result<Response, Refusal> {
	known(&shared, &headers)?;
	let file = shared
		.room()
		.review()
		.and_then(|review| review.stop(&stop))
		.and_then(|stop| stop.media.get(index))
		.map(|media| media.file.clone());
	let missing = || Refusal(StatusCode::NOT_FOUND, "there is no such file".to_owned());
	let dir = lock(&shared.media).clone();
	let file = beside(&dir, &file.ok_or_else(missing)?).ok_or_else(missing)?;
	let kind = media_type(&file).ok_or_else(missing)?;
	let bytes = std::fs::read(&file).map_err(|_| missing())?;
	Ok((
		[
			(header::CONTENT_TYPE, kind),
			(header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
			// An SVG is a page when it is opened by itself.
			(
				header::CONTENT_SECURITY_POLICY,
				"sandbox; default-src 'none'",
			),
		],
		bytes,
	)
		.into_response())
}

/// `file` in `dir`, unless a link leads it somewhere else.
fn beside(dir: &Path, file: &str) -> Option<PathBuf> {
	let dir = dir.canonicalize().ok()?;
	let file = dir.join(file).canonicalize().ok()?;
	file.starts_with(&dir).then_some(file)
}

fn media_type(file: &Path) -> Option<&'static str> {
	let extension = file.extension()?.to_str()?.to_ascii_lowercase();
	Some(match extension.as_str() {
		"png" => "image/png",
		"jpg" | "jpeg" => "image/jpeg",
		"gif" => "image/gif",
		"webp" => "image/webp",
		"avif" => "image/avif",
		"svg" => "image/svg+xml",
		"mp4" => "video/mp4",
		"webm" => "video/webm",
		"mov" => "video/quicktime",
		_ => return None,
	})
}

/// One of the review's links as a code to scan.
async fn qr(
	State(shared): State<Arc<Shared>>,
	headers: HeaderMap,
	AxumPath(what): AxumPath<String>,
) -> Result<Response, Refusal> {
	known(&shared, &headers)?;
	let link = match what.as_str() {
		"guide" => Some(&shared.links.guide),
		"before" => Some(&shared.links.before),
		"after" => Some(&shared.links.after),
		"phone" => shared.links.phone.as_ref(),
		_ => None,
	};
	let code = link
		.and_then(|link| super::page::code(link))
		.ok_or_else(|| Refusal(StatusCode::NOT_FOUND, "there is no such link".to_owned()))?;
	Ok((
		[
			(header::CONTENT_TYPE, "image/svg+xml"),
			(header::CACHE_CONTROL, "no-store"),
		],
		code,
	)
		.into_response())
}

/// The page's files. They are the same for everybody, so they need no token.
async fn interface(
	State(shared): State<Arc<Shared>>,
	method: Method,
	headers: HeaderMap,
	uri: Uri,
) -> Response {
	if method != Method::GET && method != Method::HEAD {
		return StatusCode::METHOD_NOT_ALLOWED.into_response();
	}

	let path = uri.path();

	if path.starts_with("/api/") {
		return StatusCode::NOT_FOUND.into_response();
	}

	let is_page = matches!(path, "/" | "/index.html" | "/review" | "/review/");

	if !is_page {
		return shared.interface.resolve().respond(path);
	}

	if shared.who(&headers).is_none() {
		return shared.turn_away(&headers, None);
	}

	if path != "/review" {
		return Redirect::to("/review").into_response();
	}

	match shared.interface.resolve() {
		crate::devtools::ui::Interface::Missing(_) => super::page::notice(
			StatusCode::OK,
			"The review's page isn't here yet",
			"It comes with the DevTools interface, which is being downloaded. If this doesn't \
			 change, run <code>lk devtools fetch</code>. The two versions of the app are running \
			 already: open <code>/r/&lt;token&gt;/before</code> and \
			 <code>/r/&lt;token&gt;/after</code>.",
			true,
		),
		interface => interface.respond("/"),
	}
}
