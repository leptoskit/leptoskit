//! The apps reporting to a hub, and the commands waiting for them.
//!
//! An agent opens a session with a [`Hello`], posts events, and long-polls
//! for commands. The hub `leptoskit dev` runs keeps one set of sessions, and
//! `leptoskit review` one for each version of the app.

use std::collections::BTreeMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use leptoskit_devtools_protocol::Change;
use leptoskit_devtools_protocol::Command;
use leptoskit_devtools_protocol::Event;
use leptoskit_devtools_protocol::HISTORY;
use leptoskit_devtools_protocol::Hello;
use leptoskit_devtools_protocol::SessionId;
use leptoskit_devtools_protocol::SessionInfo;
use leptoskit_devtools_protocol::SessionState;
use leptoskit_devtools_protocol::SessionView;
use leptoskit_devtools_protocol::VersionMismatch;
use serde::Deserialize;
use tokio::sync::Notify;
use tokio::sync::RwLock;
use tokio::sync::broadcast;
use uuid::Uuid;

/// How long one command long-poll waits.
pub(crate) const POLL: Duration = Duration::from_secs(25);

/// How long a session lives after its last request.
pub(crate) const EXPIRY: Duration = Duration::from_secs(60);

/// How many commands wait for one agent. Anything older is dropped: the
/// agent missed it, and the interface still shows every command through
/// the change broadcast.
const MAX_QUEUED_COMMANDS: usize = 256;

/// The apps reporting to one hub.
pub(crate) struct Sessions {
	poll: Duration,
	expiry: Duration,
	open: RwLock<BTreeMap<SessionId, Session>>,
	changes: broadcast::Sender<Change>,
}

impl Sessions {
	/// No sessions yet. A command long-poll waits for `poll`, and a session
	/// not heard from for `expiry` ends.
	pub(crate) fn new(poll: Duration, expiry: Duration) -> Arc<Self> {
		let (changes, _) = broadcast::channel(HISTORY);
		Arc::new(Self {
			poll,
			expiry,
			open: RwLock::new(BTreeMap::new()),
			changes,
		})
	}

	/// Ends the sessions of agents that went away, for as long as `runtime`
	/// runs.
	pub(crate) fn spawn_expiry(self: &Arc<Self>, runtime: &tokio::runtime::Runtime) {
		let state = Arc::clone(self);
		runtime.spawn(async move {
			let mut tick = tokio::time::interval(Duration::from_secs(10));
			loop {
				tick.tick().await;
				state.expire(now_ms()).await;
			}
		});
	}

	async fn expire(&self, now: u64) {
		let expiry = u64::try_from(self.expiry.as_millis()).unwrap_or(u64::MAX);
		let mut ended = Vec::new();
		self.open.write().await.retain(|id, session| {
			let alive = now.saturating_sub(session.info.last_seen_ms) <= expiry;

			if !alive {
				ended.push(id.clone());
			}

			alive
		});

		for session in ended {
			self.broadcast(Change::Closed { session });
		}
	}

	/// Every change from now on.
	pub(crate) fn subscribe(&self) -> broadcast::Receiver<Change> {
		self.changes.subscribe()
	}

	fn broadcast(&self, change: Change) {
		let _ = self.changes.send(change);
	}

	/// Every open session.
	pub(crate) async fn list(&self) -> Vec<SessionInfo> {
		self.open
			.read()
			.await
			.values()
			.map(|session| session.info.clone())
			.collect()
	}

	/// One session and everything it reported.
	pub(crate) async fn read(&self, id: &SessionId) -> Option<SessionState> {
		self.open.read().await.get(id).map(|session| SessionState {
			info: session.info.clone(),
			view: session.view.clone(),
		})
	}

	/// Queues a command for a session's agent, or answers `false` when there
	/// is no such session.
	pub(crate) async fn send(&self, id: &SessionId, command: Command) -> bool {
		let mut open = self.open.write().await;
		let Some(session) = open.get_mut(id) else {
			return false;
		};

		if session.commands.len() == MAX_QUEUED_COMMANDS {
			session.commands.pop_front();
			session.commands_dropped += 1;
		}

		session.commands.push_back(command.clone());
		session.notify.notify_waiters();
		self.broadcast(Change::Command {
			session: id.clone(),
			command,
		});
		true
	}

	/// What agents of one kind call.
	pub(crate) fn agent_routes(self: &Arc<Self>, agents: Agents) -> Router {
		Router::new()
			.route("/agent/sessions", post(create_session))
			.route(
				"/agent/sessions/{id}/events",
				post(move |state, id, body| events(agents, state, id, body)),
			)
			.route("/agent/sessions/{id}/commands", get(commands))
			.route("/agent/sessions/{id}/end", post(end))
			.with_state(Arc::clone(self))
	}
}

/// Who reports what an app shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Agents {
	/// A web page. The app's own code is in it too, and can send whatever the
	/// agent can.
	Page,
	/// The host of a native app, which the app's code can't speak for.
	Host,
}

impl Agents {
	/// Whether an event is what it says. Only a person presses a button of a
	/// panel, and a review takes that for their answer.
	fn may_send(self, event: &Event) -> bool {
		self == Self::Host || !matches!(event, Event::Pressed { .. })
	}
}

/// One agent session and its mirrored state.
struct Session {
	info: SessionInfo,
	view: SessionView,
	/// Commands the agent has not collected, oldest first. Capped: an
	/// agent that never polls must not grow the hub's memory forever.
	commands: VecDeque<Command>,
	/// How many commands the cap dropped from the front, so an agent's
	/// `after` still counts from the session's first command.
	commands_dropped: usize,
	notify: Arc<Notify>,
}

#[derive(Deserialize)]
struct After {
	#[serde(default)]
	after: usize,
}

/// A request the hub refuses.
pub(crate) struct ApiError {
	status: StatusCode,
	message: String,
}

impl ApiError {
	pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
		Self {
			status,
			message: message.into(),
		}
	}

	pub(crate) fn not_found() -> Self {
		Self::new(StatusCode::NOT_FOUND, "no such session")
	}
}

impl IntoResponse for ApiError {
	fn into_response(self) -> Response {
		(
			self.status,
			Json(serde_json::json!({ "error": self.message })),
		)
			.into_response()
	}
}

impl From<VersionMismatch> for ApiError {
	fn from(error: VersionMismatch) -> Self {
		Self::new(StatusCode::BAD_REQUEST, error.to_string())
	}
}

async fn create_session(
	State(state): State<Arc<Sessions>>,
	Json(hello): Json<Hello>,
) -> Result<Json<SessionId>, ApiError> {
	hello.check_protocol()?;
	let id = SessionId::new(Uuid::new_v4().to_string());
	let now = now_ms();
	let info = SessionInfo {
		id: id.clone(),
		hello,
		connected_at_ms: now,
		last_seen_ms: now,
	};
	let session = Session {
		info: info.clone(),
		view: SessionView::default(),
		commands: VecDeque::new(),
		commands_dropped: 0,
		notify: Arc::new(Notify::new()),
	};
	state.open.write().await.insert(id.clone(), session);
	state.broadcast(Change::Opened { info });
	Ok(Json(id))
}

async fn events(
	agents: Agents,
	State(state): State<Arc<Sessions>>,
	Path(id): Path<String>,
	Json(events): Json<Vec<Event>>,
) -> Result<StatusCode, ApiError> {
	let id = SessionId(id);
	{
		let mut sessions = state.open.write().await;
		let session = sessions.get_mut(&id).ok_or_else(ApiError::not_found)?;
		session.info.last_seen_ms = now_ms();

		for event in events.into_iter().filter(|event| agents.may_send(event)) {
			session.view.apply(&event);
			state.broadcast(Change::Event {
				session: id.clone(),
				event,
			});
		}
	}
	Ok(StatusCode::NO_CONTENT)
}

async fn commands(
	State(state): State<Arc<Sessions>>,
	Path(id): Path<String>,
	Query(after): Query<After>,
) -> Result<Json<Vec<Command>>, ApiError> {
	let id = SessionId(id);
	let deadline = tokio::time::Instant::now() + state.poll;

	loop {
		let (commands, notify) = {
			let mut sessions = state.open.write().await;
			let session = sessions.get_mut(&id).ok_or_else(ApiError::not_found)?;
			session.info.last_seen_ms = now_ms();
			let commands: Vec<Command> = session
				.commands
				.iter()
				// An `after` older than what the cap dropped has missed
				// those commands; it reads from the oldest retained.
				.skip(after.after.saturating_sub(session.commands_dropped))
				.cloned()
				.collect();
			(commands, Arc::clone(&session.notify))
		};

		if !commands.is_empty() {
			return Ok(Json(commands));
		}

		if tokio::time::timeout_at(deadline, notify.notified())
			.await
			.is_err()
		{
			return Ok(Json(Vec::new()));
		}
	}
}

/// An app that is closing says so, and doesn't stay listed until its session
/// expires. Ending a session that is gone already is fine.
async fn end(State(state): State<Arc<Sessions>>, Path(id): Path<String>) -> StatusCode {
	let session = SessionId(id);

	if let Some(ended) = state.open.write().await.remove(&session) {
		// Its long-poll for commands finds the session gone.
		ended.notify.notify_one();
		state.broadcast(Change::Closed { session });
	}

	StatusCode::NO_CONTENT
}

/// Now, in milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |duration| {
			u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
		})
}
