//! The live protocol: the frames a client and a server exchange over a
//! WebSocket, and the patches that keep a 2,000-message channel's update at
//! about one message's size.
//!
//! The frames are JSON, negotiated as `leptoskit.live.v1.json`. A client
//! opens `/live`, sends [`ClientFrame::Hello`], subscribes to queries with
//! [`ClientFrame::Sub`], and receives a [`ServerFrame::Transition`] whenever
//! a result changes. Every update comes with the version it reflects, so a
//! client can tell which writes it has seen.
//!
//! ```text
//! client → server                                   server → client
//! hello   { resume?: { version, queries? } }        welcome     { connection, version, heartbeat_seconds }
//! auth    { token }                                 transition  { from, to, updates: [ { id, ok | patch | err } ] }
//! sub     { id, query, args }                       done        { request, ok | err, version }
//! unsub   { id }                                    auth_status { refused | expiring }
//! mutate  { request, name, args, key? }             reconnect   { after_ms }
//! act     { request, name, args }                   pong
//! stream  { stream, name, args, credits }           item        { stream, value, cursor? }
//! credit  { stream, n }                             end         { stream, reason, err? }
//! cancel  { stream }
//! ping
//! ```
//!
//! # Versions
//!
//! Every commit to a live table takes the next version of the database's
//! change log. A transition's `to` is the version its results reflect, and
//! a `done` for a mutation or an action names the version its writes
//! committed at: once the client has applied a transition with `to` at or
//! past it, every result it holds includes them. The server sends an empty
//! transition when a commit changes none of a connection's results but the
//! connection is waiting for it, so a mutation never waits for a change
//! that won't come.
//!
//! # Resuming
//!
//! A client that reconnects sends the last `to` it applied, and the queries
//! it holds, in [`ClientFrame::Hello`]. When the change log still reaches
//! back that far, the server subscribes them again and sends one transition
//! with only the results that changed since; otherwise the transition is
//! [`full`](Transition::full).
//!
//! # Server-sent events
//!
//! Where a WebSocket can't get through, the same frames travel over HTTP:
//! `GET /live/events` streams server frames as server-sent events, each
//! transition with its `to` as the event's `id`, and the client posts its
//! own frames to `POST /live/frames?connection=<id>`, a JSON array at a
//! time, with the `connection` from `welcome`. A reconnecting event source
//! sends `Last-Event-ID`, which stands in for the hello's resume version.
//!
//! # Streams
//!
//! A stream is server output over time that isn't a query over rows: a
//! job's progress, a model's tokens, a log tail. [`ClientFrame::Stream`]
//! opens one with a number of credits, and the server sends at most that
//! many [`ServerFrame::Item`]s until [`ClientFrame::Credit`] grants more: it
//! never reads ahead of what the client has room for. A stream ends with
//! [`ServerFrame::End`], whose `reason` is one of [`EndReason`]'s names,
//! or when the client sends [`ClientFrame::Cancel`].
//!
//! [`patch`] turns two results into an [`Update::Patch`] when both are lists
//! of rows with an `id`, and into [`Update::Ok`] with the whole value
//! otherwise. Diffs keep steady-state frames small, and never lose data:
//! applying the same updates in order gives the same result as replacing
//! the value.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

/// The JSON WebSocket subprotocol every live connection can speak.
pub const SUBPROTOCOL: &str = "leptoskit.live.v1.json";

/// The LKW v1 binary columnar WebSocket subprotocol (`leptoskit_wire`).
pub const WIRE_SUBPROTOCOL: &str = leptoskit_wire::LIVE_SUBPROTOCOL;

/// Maximum payload per WebSocket frame chunk on `leptoskit.live.v1.wire`
/// before splitting so large snapshots stream with liveness ticks over slow
/// links and stay well under proxy and mobile frame limits.
pub const WS_CHUNK_BYTES: usize = 64 * 1024;

/// Maximum chunks permitted for a single reassembled WebSocket frame.
pub const MAX_WS_CHUNKS: u16 = 64;

/// How often the server sends a WebSocket ping, in seconds.
pub const HEARTBEAT_SECONDS: u64 = 30;

/// How many queries one connection may subscribe to.
pub const MAX_SUBSCRIPTIONS: usize = 256;

/// The largest result one subscription may hold, in bytes of JSON.
pub const MAX_RESULT_BYTES: usize = 512 * 1024;

/// The largest frame a connection may send, in bytes.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// How many streams one connection may hold open at once.
pub const MAX_STREAMS: usize = 64;

/// How many actions one connection may have running or awaiting replies.
pub const MAX_ACTIONS: usize = 16;

/// How many channels one connection may be in at once.
pub const MAX_CHANNELS: usize = 64;

/// The longest channel instance key, its join arguments serialized, in
/// bytes. Each instance is a room the server keeps while anyone is in it.
pub const MAX_CHANNEL_KEY_BYTES: usize = 4 * 1024;

/// The largest presence state one member may show, in bytes of JSON. Every
/// join and leave sends every member's state to every member.
pub const MAX_PRESENCE_BYTES: usize = 16 * 1024;

/// Where a server serves the live WebSocket, before `[rpc].live_path`
/// (or `[rpc].path`/live) moves it. The server-sent events routes sit
/// next to it, at `{path}/events` and `{path}/frames`.
pub const LIVE_PATH: &str = "/live";

/// Where a server-sent events connection reads server frames, next to the
/// WebSocket's [`LIVE_PATH`](crate::live::LIVE_PATH).
pub const EVENTS_PATH: &str = "/live/events";

/// Where a server-sent events connection posts its client frames, with
/// `?connection=<id>` from [`ServerFrame::Welcome`].
pub const FRAMES_PATH: &str = "/live/frames";

/// What a client sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
	/// The first frame: what the client already has, so the server can send
	/// only what changed.
	Hello {
		/// The last version the client applied, when it is resuming.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		resume: Option<Resume>,
	},
	/// Who the connection is, for a native app that can't send cookies on
	/// the upgrade request.
	Auth {
		/// The app's bearer token.
		token: String,
	},
	/// Subscribe to a query.
	Sub {
		/// The client's name for the subscription, echoed in every update.
		id: u32,
		/// The operation's name.
		query: String,
		/// Its arguments, as one JSON object.
		#[serde(default)]
		args: Value,
	},
	/// Stop a subscription.
	Unsub {
		/// The id the subscription was made with.
		id: u32,
	},
	/// Join a channel. `channel` is the instance key, the join arguments
	/// serialized; `name` is the channel operation.
	Join {
		/// The instance key: the join arguments, serialized.
		channel: String,
		/// The channel operation's name.
		name: String,
		/// The join arguments.
		#[serde(default)]
		args: Value,
		/// What this connection shows the others, or `null` for the default.
		#[serde(default)]
		state: Value,
	},
	/// Leave a channel.
	Leave {
		/// The instance key the connection joined with.
		channel: String,
	},
	/// Send a signal to everyone else in a channel.
	Signal {
		/// The instance key the connection joined with.
		channel: String,
		/// The message.
		message: Value,
	},
	/// Run a mutation. Its `request` echoes in [`ServerFrame::Done`].
	Mutate {
		/// The client's name for the call.
		request: u32,
		/// The operation's name.
		name: String,
		/// Its arguments, as one JSON object.
		#[serde(default)]
		args: Value,
		/// The idempotency key that makes a retry run once.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		key: Option<String>,
	},
	/// Run an action. Its `request` echoes in [`ServerFrame::Done`]. An
	/// action may call the outside world, so a client never sends one
	/// twice.
	Act {
		/// The client's name for the call.
		request: u32,
		/// The operation's name.
		name: String,
		/// Its arguments, as one JSON object.
		#[serde(default)]
		args: Value,
	},
	/// Open a stream with room for `credits` items.
	Stream {
		/// The client's name for the stream, echoed in its items and its
		/// end.
		stream: u32,
		/// The stream operation's name.
		name: String,
		/// Its arguments, as one JSON object.
		#[serde(default)]
		args: Value,
		/// How many items the server may send before it hears of more room.
		#[serde(default)]
		credits: u32,
	},
	/// Room for `n` more items on a stream.
	Credit {
		/// The stream's id.
		stream: u32,
		/// How many more items the client has room for.
		n: u32,
	},
	/// Stop a stream. The server sends nothing more for it.
	Cancel {
		/// The stream's id.
		stream: u32,
	},
	/// Check the connection is alive.
	Ping,
	/// A frame this version doesn't know: ignored, so a newer client can
	/// talk to an older server.
	#[serde(other)]
	Unknown,
}

/// What a resuming client already applied.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
	/// The last version the client applied: the `to` of the last
	/// transition.
	pub version: u64,
	/// The server's change-log epoch when `version` was recorded. When a
	/// restored or recreated database starts a different epoch, the server
	/// ignores `version` and sends a full transition instead of assuming
	/// reused version numbers belong to the same timeline.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub epoch: Option<String>,
	/// The queries the client holds results for. The server subscribes
	/// them again without a `done` each, and sends one transition with the
	/// results that changed since `version`. Empty for a client that sends
	/// a `sub` for each instead.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub queries: Vec<ResumeQuery>,
}

/// A query a resuming client already holds the result of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeQuery {
	/// The client's name for the subscription, as in [`ClientFrame::Sub`].
	pub id: u32,
	/// The operation's name.
	pub query: String,
	/// Its arguments, as one JSON object.
	#[serde(default)]
	pub args: Value,
}

/// What a server sends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
	/// The connection is open.
	Welcome {
		/// An opaque name for the connection, for logs.
		connection: String,
		/// The version the server starts from.
		version: u64,
		/// How often the server pings, in seconds.
		heartbeat_seconds: u64,
		/// Whether the app was built against a spec the server can no longer
		/// serve.
		#[serde(default)]
		outdated_client: bool,
		/// Identifies this server's change-log timeline so a resuming client
		/// pairs `(version, epoch)` and recovers cleanly after a database
		/// restore or reset.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		epoch: Option<String>,
	},
	/// Results changed.
	Transition(Transition),
	/// A mutation or a one-shot call finished.
	Done {
		/// The client's name for the call.
		request: u32,
		/// The result, when it succeeded.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		ok: Option<Value>,
		/// Why it failed, when it did.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		err: Option<WireError>,
		/// The version the call's writes committed at, which a transition
		/// reaching it includes; for a call that wrote no live table, the
		/// version the connection had already reached. For a subscription's
		/// first value, the version the connection had reached.
		version: u64,
	},
	/// What happened to the connection's identity.
	AuthStatus {
		/// Whether the server refused the credentials, ending the
		/// connection's subscriptions.
		#[serde(default)]
		refused: bool,
		/// Whether the credentials expire soon, so the client renews them.
		#[serde(default)]
		expiring: bool,
	},
	/// The server is going away: reconnect after `after_ms`.
	Reconnect {
		/// How long to wait, with jitter already applied.
		after_ms: u64,
	},
	/// A signal on a channel.
	Signal {
		/// The channel's name.
		channel: String,
		/// Who sent it, when the server can say.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		from: Option<String>,
		/// The signal's message.
		message: Value,
	},
	/// Who is in a channel, after a join or a leave.
	Presence {
		/// The instance key.
		channel: String,
		/// Everyone now in the channel.
		members: Vec<PresenceMember>,
	},
	/// A channel operation was refused, such as when the caller may not
	/// join.
	ChannelError {
		/// The instance key.
		channel: String,
		/// Why it failed.
		err: WireError,
	},
	/// An item from a stream.
	Item {
		/// The stream's subscription id.
		stream: u32,
		/// The item.
		value: Value,
		/// Where a resumable stream reached with this item: the client
		/// re-opens it from here after a reconnect.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		cursor: Option<Value>,
	},
	/// A stream ended.
	End {
		/// The stream's subscription id.
		stream: u32,
		/// Why it ended: one of [`EndReason`]'s names.
		reason: String,
		/// Why it failed, when `reason` is `failed`.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		err: Option<WireError>,
	},
	/// The answer to [`ClientFrame::Ping`].
	Pong,
	/// A frame this version doesn't know.
	#[serde(other)]
	Unknown,
}

/// Why a stream ended, as [`ServerFrame::End`] names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndReason {
	/// It ran out of items.
	Done,
	/// It failed, or never opened.
	Failed(WireError),
	/// The connection or the server went away first, or the connection
	/// changed who it is. A resumable stream opens again from its last
	/// cursor.
	Interrupted,
}

impl EndReason {
	/// The `reason` a frame carries: `done`, `failed`, or `interrupted`.
	#[must_use]
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Done => "done",
			Self::Failed(_) => "failed",
			Self::Interrupted => "interrupted",
		}
	}

	/// The frame that ends `stream` for this reason.
	#[must_use]
	pub fn frame(self, stream: u32) -> ServerFrame {
		let reason = self.as_str().to_owned();

		let err = match self {
			Self::Failed(error) => Some(error),
			Self::Done | Self::Interrupted => None,
		};

		ServerFrame::End {
			stream,
			reason,
			err,
		}
	}

	/// The reason an [`End`](ServerFrame::End) frame gives. A reason this
	/// version doesn't know is a failure.
	#[must_use]
	pub fn from_frame(reason: &str, err: Option<WireError>) -> Self {
		match (reason, err) {
			("done", None) => Self::Done,
			("interrupted", None) => Self::Interrupted,
			(_, Some(error)) => Self::Failed(error),
			(other, None) => Self::Failed(WireError {
				status: 500,
				message: format!("the stream ended: {other}"),
				code: None,
				retry_after: None,
			}),
		}
	}
}

/// Every result that changed in one database state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
	/// The version the client last had.
	pub from: u64,
	/// The complete version these updates reach. Prefix chunks of a split
	/// transition retain `from`; only its last chunk advances this cursor.
	/// A reconnect before that last chunk replays the unfinished changes.
	pub to: u64,
	/// The results that changed.
	pub updates: Vec<SubscriptionUpdate>,
	/// Whether every update repeats its whole value, because the client
	/// missed intermediate versions.
	#[serde(default, skip_serializing_if = "is_false")]
	pub full: bool,
}

/// One subscription's new result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionUpdate {
	/// The subscription's client-chosen id.
	pub id: u32,
	/// What the result is now.
	#[serde(flatten)]
	pub update: Update,
}

/// How a result changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Update {
	/// The result, whole.
	Ok(Value),
	/// The changes to a list of rows with ids.
	Patch(Patch),
	/// The query failed; the subscription stays, and retries on the next
	/// change.
	Err(WireError),
}

/// The changes to a keyed list: rows to drop, and rows to put in order.
///
/// Apply the removals first, then each upsert at its index, in order: it
/// replaces the row with its id there, or goes in there as a new row. An
/// upsert at an index past the end appends.
///
/// A [`Page`](crate::Page)'s result is an object whose `items` are the
/// keyed list: its patch names that `field`, and carries the object's other
/// fields that changed in `set`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Patch {
	/// The ids of the rows to remove.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub remove: Vec<String>,
	/// The rows to insert or replace, in the order they belong.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub upsert: Vec<Upsert>,
	/// Sparse field-level and append-only text updates for existing rows that
	/// stayed in place. Only connections that speak [`WIRE_SUBPROTOCOL`] get
	/// them: a client from before they existed skips this field without an
	/// error, so over JSON the server sends those rows whole, in `upsert`.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub modify: Vec<RowPatch>,
	/// The field of an object result that holds the keyed list, when the
	/// result is a page rather than a list.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub field: Option<String>,
	/// The object's other fields that changed, whole.
	#[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
	pub set: serde_json::Map<String, Value>,
}

#[cfg(feature = "live")]
impl Patch {
	/// Says the same change without [`modify`](Self::modify), for a client
	/// that may not know that field: each of its rows goes into `upsert`
	/// whole. `next` is the result this patch leads to.
	pub(crate) fn send_whole_rows(&mut self, next: &Value) {
		if self.modify.is_empty() {
			return;
		}

		let modified = std::mem::take(&mut self.modify);
		let ids: std::collections::HashSet<&str> =
			modified.iter().map(|row| row.id.as_str()).collect();
		let list = match &self.field {
			Some(field) => next.get(field),
			None => Some(next),
		};

		for (at, row) in list
			.and_then(Value::as_array)
			.into_iter()
			.flatten()
			.enumerate()
		{
			if row
				.get("id")
				.and_then(Value::as_str)
				.is_some_and(|id| ids.contains(id))
			{
				self.upsert.push(Upsert {
					at,
					value: row.clone(),
				});
			}
		}

		// Clients apply upserts in the order of where they land.
		self.upsert.sort_by_key(|upsert| upsert.at);
	}
}

/// One row of a [`Patch`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Upsert {
	/// Where the row goes, after the removals.
	pub at: usize,
	/// The row, as a JSON object with an `id`.
	pub value: Value,
}

/// Sparse in-place changes to an existing row in a [`Patch`].
///
/// Emitted instead of a full [`Upsert`] when sending only changed/removed
/// fields or append-only text deltas saves wire bytes over resending the full
/// row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RowPatch {
	/// The row's string `id`.
	pub id: String,
	/// Fields added or replaced on the row object.
	#[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
	pub set: serde_json::Map<String, Value>,
	/// Fields removed from the row object.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub unset: Vec<String>,
	/// Append-only UTF-8 string deltas applied to existing string fields.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub text: Vec<TextDelta>,
}

/// An append-only UTF-8 suffix appended to a string field on an existing row.
///
/// Applying the delta verifies that the current string field has byte length
/// `offset` before appending `chunk`, preventing silent corruption on any
/// out-of-order frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDelta {
	/// Name of the string field on the row.
	pub field: String,
	/// Expected byte length of the existing string before appending `chunk`.
	pub offset: usize,
	/// UTF-8 suffix to append.
	pub chunk: String,
}

/// Someone in a channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceMember {
	/// Who: the caller id the server signs them with.
	pub id: String,
	/// What the channel's presence says about them.
	#[serde(default)]
	pub state: Value,
}

/// A failure, as a frame reports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireError {
	/// The HTTP status the same failure would carry.
	pub status: u16,
	/// The message the caller reads.
	pub message: String,
	/// The reason's name, when the failure is a refusal the server names:
	/// `rate_limited`, or a code the app chose.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub code: Option<String>,
	/// How many seconds to wait before asking again, when the server says.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub retry_after: Option<u64>,
}

// The constructors compile with the server's live modules, which the
// `live-streams` feature builds (`live` implies it); in builds without it,
// such as an app server that depends on the auth crate alone, they are dead
// code.
#[cfg(feature = "live-streams")]
impl WireError {
	/// The failure `error` carries.
	pub(crate) fn new(error: &crate::Error) -> Self {
		Self {
			status: error.status(),
			message: error.message().to_owned(),
			code: error.code().map(str::to_owned),
			retry_after: error.retry_after().map(crate::operation::whole_seconds),
		}
	}
}

// What a session says about a frame or a stream it can't serve: with the
// stream machinery, which a database driver or `live-streams` builds.
#[cfg(any(feature = "live-streams", feature = "postgres", feature = "sqlite"))]
impl WireError {
	/// A failure that isn't an operation's, such as a frame that doesn't
	/// parse.
	#[cfg_attr(
		not(feature = "live-streams"),
		allow(dead_code, reason = "only a live session opens streams")
	)]
	pub(crate) fn invalid(message: impl Into<String>) -> Self {
		Self {
			status: 400,
			message: message.into(),
			code: None,
			retry_after: None,
		}
	}
}

impl std::fmt::Display for WireError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.message)
	}
}

impl std::error::Error for WireError {}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "serde calls `skip_serializing_if` with a reference"
)]
const fn is_false(value: &bool) -> bool {
	!*value
}

/// The update that turns `old` into `new`: a [`Patch`] when both are lists
/// of rows with string `id`s (including cheap LIS-based reorders), or both are
/// pages or wrapper objects with a single keyed-row array field and no removed
/// top-level keys, and the whole value otherwise.
#[must_use]
pub fn patch(old: &Value, new: &Value) -> Update {
	if old == new {
		return Update::Ok(new.clone());
	}

	if let Some((before, after, field, before_rows, after_rows)) = wrapper_rows(old, new) {
		return match diff(&before_rows, &after_rows) {
			Some(mut patch) => {
				patch.field = Some(field.to_owned());
				patch.set = after
					.iter()
					.filter(|(name, value)| *name != field && before.get(*name) != Some(value))
					.map(|(name, value)| (name.clone(), value.clone()))
					.collect();
				Update::Patch(patch)
			}
			None => Update::Ok(new.clone()),
		};
	}

	match diff_rows(old, new) {
		Some(patch) => Update::Patch(patch),
		None => Update::Ok(new.clone()),
	}
}

type WrapperRows<'a> = (
	&'a serde_json::Map<String, Value>,
	&'a serde_json::Map<String, Value>,
	&'a str,
	Vec<(&'a str, &'a Value)>,
	Vec<(&'a str, &'a Value)>,
);

/// Extracts a patchable object wrapper and its keyed-row array field when both
/// `old` and `new` are `Page { items, end, has_more }` or share a single
/// keyed-row array field with no removed top-level keys.
fn wrapper_rows<'a>(old: &'a Value, new: &'a Value) -> Option<WrapperRows<'a>> {
	if let (Some(before), Some(after)) = (page_fields(old), page_fields(new)) {
		let before_rows = rows(&before["items"])?;
		let after_rows = rows(&after["items"])?;
		return Some((before, after, "items", before_rows, after_rows));
	}

	let (Some(before), Some(after)) = (old.as_object(), new.as_object()) else {
		return None;
	};

	// `Patch` carries `set` for added/updated top-level fields, not top-level `unset`.
	if !before.keys().all(|key| after.contains_key(key)) {
		return None;
	}

	type WrapperCandidate<'a> = (
		&'a str,
		Vec<(&'a str, &'a Value)>,
		Vec<(&'a str, &'a Value)>,
	);

	let mut candidate: Option<WrapperCandidate<'a>> = None;
	for (key, after_val) in after {
		let Some(before_val) = before.get(key) else {
			continue;
		};
		let (Some(before_arr), Some(after_arr)) = (before_val.as_array(), after_val.as_array())
		else {
			continue;
		};
		if before_arr.is_empty() && after_arr.is_empty() {
			continue;
		}
		if let (Some(before_rows), Some(after_rows)) = (rows(before_val), rows(after_val)) {
			if candidate.is_some() {
				return None;
			}
			candidate = Some((key.as_str(), before_rows, after_rows));
		}
	}

	let (field, before_rows, after_rows) = candidate?;
	Some((before, after, field, before_rows, after_rows))
}

/// A page's fields, when `value` is shaped exactly like one: `items`,
/// `end` and `has_more`.
fn page_fields(value: &Value) -> Option<&serde_json::Map<String, Value>> {
	let fields = value.as_object()?;
	let shaped = fields.len() == 3
		&& fields.get("items").is_some_and(Value::is_array)
		&& fields.contains_key("end")
		&& fields.get("has_more").is_some_and(Value::is_boolean);
	shaped.then_some(fields)
}

/// The patch between two lists of rows with ids, when one can say it.
fn diff_rows(old: &Value, new: &Value) -> Option<Patch> {
	match (rows(old), rows(new)) {
		(Some(before), Some(after)) => diff(&before, &after),
		_ => None,
	}
}

/// The `(id, row)` pairs of a JSON array of objects with string ids.
fn rows(value: &Value) -> Option<Vec<(&str, &Value)>> {
	let items = value.as_array()?;
	items
		.iter()
		.map(|item| {
			let id = item.get("id")?.as_str()?;
			Some((id, item))
		})
		.collect()
}

/// Returns a mask marking the indices belonging to one longest strictly
/// increasing subsequence of `seq` (`O(K log K)` patience sorting).
fn longest_increasing_subsequence(seq: &[usize]) -> Vec<bool> {
	let n = seq.len();
	let mut in_lis = vec![false; n];
	if n == 0 {
		return in_lis;
	}

	let mut tails: Vec<usize> = Vec::with_capacity(n);
	let mut prev: Vec<Option<usize>> = vec![None; n];

	for (i, &val) in seq.iter().enumerate() {
		let pos = tails.partition_point(|&tail_idx| seq[tail_idx] < val);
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
		in_lis[idx] = true;
		cur = prev[idx];
	}

	in_lis
}

/// The patch from `before` to `after`, or `None` when a patch can't express
/// the change cleanly: two rows share an id, or a reorder would send at least
/// as many operations as a full snapshot.
fn diff(before: &[(&str, &Value)], after: &[(&str, &Value)]) -> Option<Patch> {
	let mut before_index: std::collections::HashMap<&str, (usize, &Value)> =
		std::collections::HashMap::with_capacity(before.len());
	for (pos, &(id, row)) in before.iter().enumerate() {
		if before_index.insert(id, (pos, row)).is_some() {
			return None;
		}
	}

	let mut after_ids: std::collections::HashSet<&str> =
		std::collections::HashSet::with_capacity(after.len());
	let mut stayed_ids: Vec<&str> = Vec::with_capacity(after.len().min(before.len()));
	let mut stayed_pos: Vec<usize> = Vec::with_capacity(after.len().min(before.len()));
	let mut ordered = true;
	let mut last_pos: Option<usize> = None;

	for &(id, _) in after {
		if !after_ids.insert(id) {
			return None;
		}
		if let Some(&(pos, _)) = before_index.get(id) {
			if last_pos.is_some_and(|prev| pos < prev) {
				ordered = false;
			}
			last_pos = Some(pos);
			stayed_ids.push(id);
			stayed_pos.push(pos);
		}
	}

	let mut moved_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
	if !ordered {
		let in_lis = longest_increasing_subsequence(&stayed_pos);
		for (id, kept) in stayed_ids.into_iter().zip(in_lis) {
			if !kept {
				moved_ids.insert(id);
			}
		}
	}
	let moved_count = moved_ids.len();

	let remove: Vec<String> = before
		.iter()
		.filter(|(id, _)| !after_ids.contains(id) || moved_ids.contains(id))
		.map(|&(id, _)| id.to_owned())
		.collect();

	let mut upsert = Vec::new();
	let mut modify = Vec::new();

	for (at, &(id, row)) in after.iter().enumerate() {
		if moved_ids.contains(id) {
			upsert.push(Upsert {
				at,
				value: row.clone(),
			});
			continue;
		}
		match before_index.get(id) {
			Some(&(_, old_row)) if old_row == row => {}
			Some(&(_, old_row)) => {
				if let Some(row_patch) = diff_row(id, old_row, row) {
					modify.push(row_patch);
				} else {
					upsert.push(Upsert {
						at,
						value: row.clone(),
					});
				}
			}
			None => upsert.push(Upsert {
				at,
				value: row.clone(),
			}),
		}
	}

	if moved_count > 0 && remove.len() + upsert.len() >= after.len() {
		return None;
	}

	Some(Patch {
		remove,
		upsert,
		modify,
		..Patch::default()
	})
}

/// Computes the serialized compact JSON byte length of `value` without
/// allocating an intermediate buffer.
pub(crate) fn json_encoded_len<T: Serialize + ?Sized>(
	value: &T,
) -> Result<usize, serde_json::Error> {
	struct CountingWriter(usize);

	impl std::io::Write for CountingWriter {
		fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
			self.0 += buf.len();
			Ok(buf.len())
		}

		fn flush(&mut self) -> std::io::Result<()> {
			Ok(())
		}
	}

	let mut writer = CountingWriter(0);
	serde_json::to_writer(&mut writer, value)?;
	Ok(writer.0)
}

/// Minimum existing UTF-8 byte length before a growing string field emits an
/// append-only [`TextDelta`] instead of resending the entire field.
const TEXT_DELTA_MIN_PREFIX_BYTES: usize = 32;

/// Computes a sparse [`RowPatch`] for an existing row when doing so saves wire
/// bytes over a full [`Upsert`] (for instance, append-only streaming text or
/// mutating a subset of fields on a multi-field row).
fn diff_row(id: &str, old: &Value, new: &Value) -> Option<RowPatch> {
	let (Some(before), Some(after)) = (old.as_object(), new.as_object()) else {
		return None;
	};

	let mut set = serde_json::Map::new();
	let mut text = Vec::new();
	let mut unchanged_non_id = 0usize;

	for (key, next_val) in after {
		if key == "id" {
			continue;
		}
		match before.get(key) {
			Some(prev_val) if prev_val == next_val => {
				unchanged_non_id += 1;
			}
			Some(Value::String(prev_str)) if next_val.is_string() => {
				let next_str = next_val.as_str().unwrap_or_default();
				if prev_str.len() >= TEXT_DELTA_MIN_PREFIX_BYTES
					&& next_str.len() > prev_str.len()
					&& next_str.starts_with(prev_str.as_str())
				{
					text.push(TextDelta {
						field: key.clone(),
						offset: prev_str.len(),
						chunk: next_str[prev_str.len()..].to_owned(),
					});
				} else {
					set.insert(key.clone(), next_val.clone());
				}
			}
			_ => {
				set.insert(key.clone(), next_val.clone());
			}
		}
	}

	let unset: Vec<String> = before
		.keys()
		.filter(|key| *key != "id" && !after.contains_key(*key))
		.cloned()
		.collect();

	if text.is_empty() && unchanged_non_id == 0 {
		return None;
	}

	let candidate = RowPatch {
		id: id.to_owned(),
		set,
		unset,
		text,
	};

	// Only emit a RowPatch when its JSON representation is strictly smaller
	// than resending the full row object (always true for meaningful text
	// deltas or multi-field rows with unchanged fields).
	let patch_len = json_encoded_len(&candidate).ok()?;
	let full_len = json_encoded_len(new).ok()?;
	(patch_len < full_len).then_some(candidate)
}

/// Applies an [`Update`] to a value. A patch on something that isn't a
/// keyed list leaves `value` alone: the server only sends patches for what
/// it described.
pub fn apply(value: &mut Value, update: &Update) {
	match update {
		Update::Ok(next) => *value = next.clone(),
		Update::Err(_) => {}
		Update::Patch(patch) => {
			let list = match &patch.field {
				Some(field) => {
					let Some(fields) = value.as_object_mut() else {
						return;
					};

					for (name, changed) in &patch.set {
						fields.insert(name.clone(), changed.clone());
					}

					fields.get_mut(field)
				}
				None => Some(value),
			};

			let Some(items) = list.and_then(Value::as_array_mut) else {
				return;
			};

			apply_patch_removals(items, &patch.remove);

			// Upserts come in order of where they land: the row already at
			// that place is the one being replaced, or else the upsert is a
			// new row that goes in there.
			for upsert in &patch.upsert {
				let id = upsert.value.get("id").and_then(Value::as_str);
				let at = upsert.at.min(items.len());

				match items.get_mut(at) {
					Some(slot) if id.is_some() && slot.get("id").and_then(Value::as_str) == id => {
						*slot = upsert.value.clone();
					}

					_ => items.insert(at, upsert.value.clone()),
				}
			}

			apply_patch_modifications(items, &patch.modify);
		}
	}
}

fn apply_patch_removals(items: &mut Vec<Value>, remove: &[String]) {
	if remove.is_empty() {
		return;
	}

	if remove.len() > 4 {
		let removed: std::collections::HashSet<&str> = remove.iter().map(String::as_str).collect();
		items.retain(|item| {
			item.get("id")
				.and_then(Value::as_str)
				.is_none_or(|id| !removed.contains(id))
		});
	} else {
		items.retain(|item| {
			item.get("id")
				.and_then(Value::as_str)
				.is_none_or(|id| !remove.iter().any(|removed| removed == id))
		});
	}
}

fn apply_patch_modifications(items: &mut [Value], modify: &[RowPatch]) {
	if modify.len() > 2 {
		let mut by_id: std::collections::HashMap<&str, usize> =
			std::collections::HashMap::with_capacity(modify.len());
		let unique = modify
			.iter()
			.enumerate()
			.all(|(idx, row_patch)| by_id.insert(row_patch.id.as_str(), idx).is_none());

		if unique {
			for item in items.iter_mut() {
				let Some(patch_idx) = item
					.get("id")
					.and_then(Value::as_str)
					.and_then(|id| by_id.remove(id))
				else {
					continue;
				};
				apply_row_patch_slot(item, &modify[patch_idx]);
				if by_id.is_empty() {
					break;
				}
			}
			return;
		}
	}

	for row_patch in modify {
		apply_row_patch(items, row_patch);
	}
}

fn apply_row_patch(items: &mut [Value], row_patch: &RowPatch) {
	let Some(slot) = items
		.iter_mut()
		.find(|item| item.get("id").and_then(Value::as_str) == Some(row_patch.id.as_str()))
	else {
		return;
	};
	apply_row_patch_slot(slot, row_patch);
}

fn apply_row_patch_slot(slot: &mut Value, row_patch: &RowPatch) {
	let Some(fields) = slot.as_object_mut() else {
		return;
	};

	for key in &row_patch.unset {
		fields.remove(key);
	}
	for (key, next_val) in &row_patch.set {
		fields.insert(key.clone(), next_val.clone());
	}
	for delta in &row_patch.text {
		if let Some(Value::String(existing)) = fields.get_mut(&delta.field)
			&& existing.len() == delta.offset
		{
			existing.push_str(&delta.chunk);
		}
	}
}

/// Encodes a live protocol frame (`ClientFrame` or `ServerFrame`) into a
/// self-describing LKW v1 binary frame with Auto-LZ4 compression and columnar
/// `SoA` encoding for arrays of row objects.
///
/// # Errors
///
/// Returns an error string if the frame cannot be serialized to LKW v1.
pub fn encode_wire_frame<T: Serialize + ?Sized>(frame: &T) -> Result<Vec<u8>, String> {
	let value = serde_json::to_value(frame).map_err(|error| error.to_string())?;
	leptoskit_wire::from_json_value(&value, leptoskit_wire::Options::lz4())
		.map_err(|error| error.to_string())
}

/// Decodes an LKW v1 binary live protocol frame into `T`.
///
/// # Errors
///
/// Returns an error string if the LKW frame is malformed, exceeds decoding
/// limits, or does not match `T`.
pub fn decode_wire_frame<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
	let limits = leptoskit_wire::Limits::default();
	let value = leptoskit_wire::to_json_value_with(bytes, None, &limits)
		.map_err(|error| error.to_string())?;
	serde_json::from_value(value).map_err(|error| error.to_string())
}

/// Encodes a live protocol frame (`ClientFrame` or `ServerFrame`) into an LKW
/// v1 binary frame using a per-connection [`leptoskit_wire::SchemaCache`].
///
/// The first frame with a given schema embeds its schema table; subsequent
/// frames with the same schema fingerprint omit the schema table and reference
/// it by hash.
///
/// # Errors
///
/// Returns an error string if the frame cannot be serialized to LKW v1.
pub fn encode_wire_frame_cached<T: Serialize + ?Sized>(
	cache: &mut leptoskit_wire::SchemaCache,
	frame: &T,
) -> Result<Vec<u8>, String> {
	let value = serde_json::to_value(frame).map_err(|error| error.to_string())?;
	cache
		.encode_json_value(&value, leptoskit_wire::Options::lz4())
		.map_err(|error| error.to_string())
}

/// Decodes an LKW v1 binary live protocol frame into `T` using a per-connection
/// [`leptoskit_wire::SchemaCache`].
///
/// Newly observed self-describing schemas are cached for subsequent
/// schema-reference frames on the same connection.
///
/// # Errors
///
/// Returns an error string if the LKW frame is malformed, references an unknown
/// schema, exceeds decoding limits, or does not match `T`.
pub fn decode_wire_frame_cached<T: serde::de::DeserializeOwned>(
	cache: &mut leptoskit_wire::SchemaCache,
	bytes: &[u8],
) -> Result<T, String> {
	let limits = leptoskit_wire::Limits::default();
	let value = cache
		.decode_json_value(bytes, &limits)
		.map_err(|error| error.to_string())?;
	serde_json::from_value(value).map_err(|error| error.to_string())
}

/// Magic prefix identifying a chunked binary WebSocket frame (`LKC\x01`),
/// disjoint from standard LKW v1 frames (`LKW\x01`).
const BINARY_CHUNK_MAGIC: [u8; 4] = *b"LKC\x01";
const BINARY_CHUNK_HEADER_LEN: usize = 12;

/// Prefix byte identifying a chunked UTF-8 text WebSocket frame (ASCII Record
/// Separator `U+001E`, which never starts valid JSON).
const TEXT_CHUNK_PREFIX: char = '\x1e';

/// Maximum simultaneous in-flight chunked transfers per connection.
const MAX_CONCURRENT_CHUNK_TRANSFERS: usize = 4;

/// Maximum aggregate reassembly buffer across all active transfers on one
/// connection.
const MAX_REASSEMBLED_BYTES: usize = 2 * MAX_FRAME_BYTES;

/// Splits a binary wire frame into `<= chunk_size` chunks prefixed with
/// `LKC\x01` when it exceeds `chunk_size`, or returns the single payload
/// untouched with zero framing overhead when it already fits.
#[must_use]
pub fn chunk_binary_frame(transfer_id: u32, payload: &[u8], chunk_size: usize) -> Vec<Vec<u8>> {
	let chunk_size = chunk_size.max(1);
	if payload.len() <= chunk_size {
		return vec![payload.to_vec()];
	}

	let total_usize = payload.len().div_ceil(chunk_size);
	let Ok(total) = u16::try_from(total_usize) else {
		return vec![payload.to_vec()];
	};

	let mut chunks = Vec::with_capacity(total_usize);
	for (idx, slice) in payload.chunks(chunk_size).enumerate() {
		let index = u16::try_from(idx).unwrap_or(u16::MAX);
		let mut part = Vec::with_capacity(BINARY_CHUNK_HEADER_LEN + slice.len());
		part.extend_from_slice(&BINARY_CHUNK_MAGIC);
		part.extend_from_slice(&transfer_id.to_le_bytes());
		part.extend_from_slice(&index.to_le_bytes());
		part.extend_from_slice(&total.to_le_bytes());
		part.extend_from_slice(slice);
		chunks.push(part);
	}
	chunks
}

/// Splits a UTF-8 JSON frame into `<= chunk_size` chunks prefixed with
/// `\x1e<id>:<index>/<total>\n` on valid UTF-8 character boundaries, or
/// returns the single frame untouched when it fits.
#[must_use]
pub fn chunk_text_frame(transfer_id: u32, payload: &str, chunk_size: usize) -> Vec<String> {
	let chunk_size = chunk_size.max(4);
	if payload.len() <= chunk_size {
		return vec![payload.to_owned()];
	}

	let mut slices = Vec::new();
	let mut start = 0;
	while start < payload.len() {
		let mut end = (start + chunk_size).min(payload.len());
		while end > start && !payload.is_char_boundary(end) {
			end -= 1;
		}
		slices.push(&payload[start..end]);
		start = end;
	}

	let Ok(total) = u16::try_from(slices.len()) else {
		return vec![payload.to_owned()];
	};

	slices
		.into_iter()
		.enumerate()
		.map(|(index, slice)| format!("{TEXT_CHUNK_PREFIX}{transfer_id}:{index}/{total}\n{slice}"))
		.collect()
}

/// Outcome of feeding one incoming WebSocket message into [`FrameReassembler`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reassembled<T> {
	/// A complete frame ready for decoding (either unchunked or newly finished).
	Complete(T),
	/// A valid intermediate chunk was buffered; callers should treat this as a
	/// liveness tick so large transfers over slow links do not trip heartbeat
	/// timeouts.
	Pending,
	/// A malformed or out-of-budget chunk was rejected.
	Invalid(String),
}

struct PartialTransfer {
	total: u16,
	received: u16,
	total_bytes: usize,
	parts: Vec<Option<Vec<u8>>>,
}

/// Bounded per-connection reassembler for chunked binary (`LKC\x01`) and text
/// (`\x1e`) WebSocket frames.
#[derive(Default)]
pub struct FrameReassembler {
	transfers: std::collections::HashMap<u32, PartialTransfer>,
	buffered_bytes: usize,
	max_total_bytes: usize,
}

impl FrameReassembler {
	/// Creates a reassembler bounded by `MAX_REASSEMBLED_BYTES` (`2 MiB`).
	#[must_use]
	pub fn new() -> Self {
		Self::with_limit(MAX_REASSEMBLED_BYTES)
	}

	/// Creates a reassembler with an explicit aggregate byte limit.
	#[must_use]
	pub fn with_limit(max_total_bytes: usize) -> Self {
		Self {
			transfers: std::collections::HashMap::new(),
			buffered_bytes: 0,
			max_total_bytes: max_total_bytes.max(1),
		}
	}

	/// Drops all in-flight partial transfers (e.g., on reconnect).
	pub fn clear(&mut self) {
		self.transfers.clear();
		self.buffered_bytes = 0;
	}

	/// Feeds one binary WebSocket payload. Non-chunked payloads pass straight
	/// through as [`Reassembled::Complete`].
	pub fn push_binary(&mut self, data: Vec<u8>) -> Reassembled<Vec<u8>> {
		if !data.starts_with(&BINARY_CHUNK_MAGIC) {
			return Reassembled::Complete(data);
		}
		if data.len() < BINARY_CHUNK_HEADER_LEN {
			return Reassembled::Invalid("truncated binary chunk header".to_owned());
		}

		let transfer_id = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
		let index = u16::from_le_bytes([data[8], data[9]]);
		let total = u16::from_le_bytes([data[10], data[11]]);
		let payload = data[BINARY_CHUNK_HEADER_LEN..].to_vec();
		self.push_part(transfer_id, index, total, payload)
	}

	/// Feeds one text WebSocket payload. Plain JSON frames pass straight
	/// through as [`Reassembled::Complete`].
	pub fn push_text(&mut self, text: String) -> Reassembled<String> {
		let Some(rest) = text.strip_prefix(TEXT_CHUNK_PREFIX) else {
			return Reassembled::Complete(text);
		};
		let Some((header, body)) = rest.split_once('\n') else {
			return Reassembled::Invalid("malformed text chunk header".to_owned());
		};
		let Some((transfer_str, pos_str)) = header.split_once(':') else {
			return Reassembled::Invalid("malformed text chunk header".to_owned());
		};
		let Some((part_str, total_str)) = pos_str.split_once('/') else {
			return Reassembled::Invalid("malformed text chunk header".to_owned());
		};
		let (Ok(transfer_id), Ok(index), Ok(total)) = (
			transfer_str.parse::<u32>(),
			part_str.parse::<u16>(),
			total_str.parse::<u16>(),
		) else {
			return Reassembled::Invalid("invalid text chunk coordinates".to_owned());
		};

		match self.push_part(transfer_id, index, total, body.as_bytes().to_vec()) {
			Reassembled::Complete(bytes) => match String::from_utf8(bytes) {
				Ok(joined) => Reassembled::Complete(joined),
				Err(_) => Reassembled::Invalid("reassembled text chunk is not UTF-8".to_owned()),
			},
			Reassembled::Pending => Reassembled::Pending,
			Reassembled::Invalid(reason) => Reassembled::Invalid(reason),
		}
	}

	fn push_part(
		&mut self,
		transfer_id: u32,
		index: u16,
		total: u16,
		payload: Vec<u8>,
	) -> Reassembled<Vec<u8>> {
		if !(2..=MAX_WS_CHUNKS).contains(&total) || index >= total {
			return Reassembled::Invalid("chunk header out of bounds".to_owned());
		}

		let limit = if self.max_total_bytes == 0 {
			MAX_REASSEMBLED_BYTES
		} else {
			self.max_total_bytes
		};
		if self.buffered_bytes.saturating_add(payload.len()) > limit {
			return Reassembled::Invalid("chunk reassembly exceeded memory limit".to_owned());
		}

		if !self.transfers.contains_key(&transfer_id)
			&& self.transfers.len() >= MAX_CONCURRENT_CHUNK_TRANSFERS
		{
			return Reassembled::Invalid("too many concurrent chunked transfers".to_owned());
		}

		let entry = self
			.transfers
			.entry(transfer_id)
			.or_insert_with(|| PartialTransfer {
				total,
				received: 0,
				total_bytes: 0,
				parts: vec![None; usize::from(total)],
			});
		if entry.total != total {
			return Reassembled::Invalid("conflicting chunk total".to_owned());
		}
		let slot = &mut entry.parts[usize::from(index)];
		if slot.is_some() {
			return Reassembled::Invalid("duplicate chunk index".to_owned());
		}

		let len = payload.len();
		*slot = Some(payload);
		entry.received += 1;
		entry.total_bytes += len;
		self.buffered_bytes += len;

		if entry.received < entry.total {
			return Reassembled::Pending;
		}

		let completed = self.transfers.remove(&transfer_id).expect("just updated");
		self.buffered_bytes = self.buffered_bytes.saturating_sub(completed.total_bytes);
		let mut joined = Vec::with_capacity(completed.total_bytes);
		for part in completed.parts.into_iter().flatten() {
			joined.extend_from_slice(&part);
		}
		Reassembled::Complete(joined)
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	#[test]
	fn frames_round_trip_through_json() {
		let frames = [
			ClientFrame::Hello {
				resume: Some(Resume {
					version: 7,
					epoch: Some("epoch-1".into()),
					queries: vec![ResumeQuery {
						id: 1,
						query: "messages".into(),
						args: json!({ "channel": "general" }),
					}],
				}),
			},
			ClientFrame::Act {
				request: 3,
				name: "summarize".into(),
				args: json!({}),
			},
			ClientFrame::Auth {
				token: "abc".into(),
			},
			ClientFrame::Sub {
				id: 1,
				query: "messages".into(),
				args: json!({ "channel": "general" }),
			},
			ClientFrame::Unsub { id: 1 },
			ClientFrame::Mutate {
				request: 2,
				name: "send_message".into(),
				args: json!({}),
				key: Some("k".into()),
			},
			ClientFrame::Stream {
				stream: 5,
				name: "tokens".into(),
				args: json!({ "prompt": "hi" }),
				credits: 8,
			},
			ClientFrame::Credit { stream: 5, n: 4 },
			ClientFrame::Cancel { stream: 5 },
			ClientFrame::Ping,
		];

		for frame in frames {
			let json = serde_json::to_string(&frame).unwrap();
			let back: ClientFrame = serde_json::from_str(&json).unwrap();
			assert_eq!(back, frame);
		}

		let frames = [
			ServerFrame::Welcome {
				connection: "c1".into(),
				version: 0,
				heartbeat_seconds: 30,
				outdated_client: false,
				epoch: Some("epoch-1".into()),
			},
			ServerFrame::Transition(Transition {
				from: 0,
				to: 1,
				updates: vec![SubscriptionUpdate {
					id: 1,
					update: Update::Ok(json!([{ "id": "a" }])),
				}],
				full: false,
			}),
			ServerFrame::Done {
				request: 2,
				ok: Some(json!("ok")),
				err: None,
				version: 1,
			},
			ServerFrame::AuthStatus {
				refused: false,
				expiring: true,
			},
			ServerFrame::Reconnect { after_ms: 250 },
			ServerFrame::Item {
				stream: 5,
				value: json!("tok"),
				cursor: Some(json!(3)),
			},
			EndReason::Failed(WireError {
				status: 500,
				message: "gone".into(),
				code: None,
				retry_after: None,
			})
			.frame(5),
			EndReason::Done.frame(5),
			ServerFrame::Pong,
		];

		for frame in frames {
			let json = serde_json::to_string(&frame).unwrap();
			let back: ServerFrame = serde_json::from_str(&json).unwrap();
			assert_eq!(back, frame);
		}
	}

	#[test]
	fn an_older_stream_frame_still_parses() {
		assert_eq!(
			serde_json::from_str::<ServerFrame>(r#"{"type":"end","stream":2,"reason":"done"}"#)
				.unwrap(),
			EndReason::Done.frame(2)
		);
		assert_eq!(
			serde_json::from_str::<ServerFrame>(r#"{"type":"item","stream":2,"value":1}"#).unwrap(),
			ServerFrame::Item {
				stream: 2,
				value: json!(1),
				cursor: None,
			}
		);
		assert_eq!(EndReason::from_frame("done", None), EndReason::Done);
		assert_eq!(
			EndReason::from_frame("interrupted", None),
			EndReason::Interrupted
		);
		assert!(matches!(
			EndReason::from_frame("later", None),
			EndReason::Failed(_)
		));
	}

	#[test]
	fn an_older_hello_still_parses() {
		assert_eq!(
			serde_json::from_str::<ClientFrame>(r#"{"type":"hello","resume":{"version":4}}"#)
				.unwrap(),
			ClientFrame::Hello {
				resume: Some(Resume {
					version: 4,
					epoch: None,
					queries: Vec::new(),
				}),
			}
		);
		assert_eq!(
			serde_json::from_str::<ServerFrame>(
				r#"{"type":"welcome","connection":"c1","version":0,"heartbeat_seconds":30}"#
			)
			.unwrap(),
			ServerFrame::Welcome {
				connection: "c1".into(),
				version: 0,
				heartbeat_seconds: 30,
				outdated_client: false,
				epoch: None,
			}
		);
	}

	#[test]
	fn unknown_frames_are_ignored() {
		assert_eq!(
			serde_json::from_str::<ClientFrame>(r#"{"type":"future"}"#).unwrap(),
			ClientFrame::Unknown
		);
		assert_eq!(
			serde_json::from_str::<ServerFrame>(r#"{"type":"future"}"#).unwrap(),
			ServerFrame::Unknown
		);
	}

	#[test]
	fn lists_of_rows_change_by_patch() {
		let before = json!([
			{ "id": "a", "body": "one" },
			{ "id": "b", "body": "two" },
			{ "id": "c", "body": "three" }
		]);
		let after = json!([
			{ "id": "a", "body": "one" },
			{ "id": "b", "body": "TWO" },
			{ "id": "d", "body": "four" }
		]);

		let Update::Patch(patch) = patch(&before, &after) else {
			panic!("a keyed list patches");
		};
		assert_eq!(patch.remove, ["c"]);
		assert_eq!(
			patch.upsert,
			[
				Upsert {
					at: 1,
					value: json!({ "id": "b", "body": "TWO" })
				},
				Upsert {
					at: 2,
					value: json!({ "id": "d", "body": "four" })
				}
			]
		);

		let mut applied = before.clone();
		apply(&mut applied, &Update::Patch(patch));
		assert_eq!(applied, after);
	}

	#[test]
	fn a_row_inserted_before_others_goes_in_rather_than_over() {
		let before = json!([{ "id": "b" }, { "id": "d" }]);
		let after = json!([{ "id": "a" }, { "id": "b" }, { "id": "c" }, { "id": "d", "n": 1 }]);
		let update = patch(&before, &after);
		assert!(matches!(update, Update::Patch(_)));
		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, after);
	}

	#[test]
	fn a_page_changes_by_a_patch_of_its_items() {
		let before = json!({
			"items": [{ "id": "a", "n": 1 }, { "id": "b", "n": 2 }],
			"end": "\"b\"",
			"has_more": false
		});
		let after = json!({
			"items": [{ "id": "a", "n": 1 }, { "id": "b", "n": 3 }, { "id": "c", "n": 4 }],
			"end": "\"c\"",
			"has_more": true
		});

		let Update::Patch(page_patch) = patch(&before, &after) else {
			panic!("a page patches");
		};
		assert_eq!(page_patch.field.as_deref(), Some("items"));
		assert_eq!(page_patch.upsert.len(), 2);
		assert_eq!(page_patch.set.len(), 2, "end and has_more changed");

		let mut applied = before.clone();
		apply(&mut applied, &Update::Patch(page_patch));
		assert_eq!(applied, after);

		// Wrapper objects with a single keyed-row array field and no removed
		// top-level keys also patch cleanly.
		let other = json!({ "items": [{ "id": "a" }], "total": 1 });
		let grown = json!({ "items": [{ "id": "a" }, { "id": "b" }], "total": 2 });
		let wrapper_update = patch(&other, &grown);
		assert!(
			matches!(wrapper_update, Update::Patch(ref p) if p.field.as_deref() == Some("items"))
		);
		let mut applied_other = other.clone();
		apply(&mut applied_other, &wrapper_update);
		assert_eq!(applied_other, grown);

		// Removing a top-level key or having multiple keyed-row arrays falls back to whole value.
		let dropped_key = json!({ "items": [{ "id": "a" }, { "id": "b" }] });
		assert_eq!(patch(&other, &dropped_key), Update::Ok(dropped_key.clone()));

		let two_lists_before = json!({ "a": [{ "id": "1" }], "b": [{ "id": "2" }] });
		let two_lists_after = json!({ "a": [{ "id": "1" }, { "id": "3" }], "b": [{ "id": "2" }] });
		assert_eq!(
			patch(&two_lists_before, &two_lists_after),
			Update::Ok(two_lists_after.clone())
		);
	}

	#[test]
	fn a_reorder_or_a_shape_without_ids_sends_the_whole_value() {
		let before = json!([{ "id": "a" }, { "id": "b" }]);
		let ast = json!([{ "id": "b" }, { "id": "a" }]);
		assert_eq!(patch(&before, &ast), Update::Ok(ast.clone()));

		let object = json!({ "id": "a" });
		let other = json!({ "id": "b" });
		assert_eq!(patch(&object, &other), Update::Ok(other.clone()));

		let missing = json!([{ "body": "no id" }]);
		assert_eq!(patch(&before, &missing), Update::Ok(missing.clone()));
	}

	#[test]
	fn applying_an_ok_replaces_the_value_and_an_error_keeps_it() {
		let mut value = json!([{ "id": "a" }]);
		apply(&mut value, &Update::Ok(json!([])));
		assert_eq!(value, json!([]));

		let kept = value.clone();
		apply(
			&mut value,
			&Update::Err(WireError {
				status: 500,
				message: "no connection".to_owned(),
				code: None,
				retry_after: None,
			}),
		);
		assert_eq!(value, kept);
	}

	#[test]
	fn sparse_row_patch_sends_only_changed_and_unset_fields() {
		let before = json!([
			{
				"id": "m1",
				"author": "ada@example.com",
				"created_at": "2026-12-29T10:00:00Z",
				"channel": "engineering-low-latency",
				"body": "Initial message with plenty of metadata fields attached",
				"draft": true,
				"pinned": false
			}
		]);
		let after = json!([
			{
				"id": "m1",
				"author": "ada@example.com",
				"created_at": "2026-12-29T10:00:00Z",
				"channel": "engineering-low-latency",
				"body": "Initial message with plenty of metadata fields attached",
				"pinned": true
			}
		]);

		let update = patch(&before, &after);
		let Update::Patch(ref p) = update else {
			panic!("expected sparse RowPatch");
		};
		assert!(p.upsert.is_empty(), "existing row should modify in place");
		assert_eq!(p.modify.len(), 1);
		assert_eq!(p.modify[0].id, "m1");
		assert_eq!(p.modify[0].set.get("pinned"), Some(&json!(true)));
		assert_eq!(p.modify[0].unset, vec!["draft".to_owned()]);
		assert!(p.modify[0].text.is_empty());

		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, after);
	}

	#[test]
	fn append_only_streaming_text_emits_linear_text_deltas_instead_of_quadratic_full_rows() {
		let mut current = json!([
			{
				"id": "turn-1",
				"role": "assistant",
				"body": "Streaming response prefix that exceeds the minimum delta threshold: "
			}
		]);

		let mut delta_bytes = 0usize;
		let mut full_row_bytes = 0usize;

		for step in 0..40 {
			let mut next = current.clone();
			let token = format!("token-{step:02} ");
			next[0]["body"] =
				Value::String(format!("{}{token}", current[0]["body"].as_str().unwrap()));

			let update = patch(&current, &next);
			let Update::Patch(ref p) = update else {
				panic!("expected Update::Patch at step {step}");
			};
			assert!(p.upsert.is_empty());
			assert_eq!(p.modify.len(), 1);
			assert_eq!(p.modify[0].text.len(), 1);
			assert_eq!(p.modify[0].text[0].field, "body");
			assert_eq!(p.modify[0].text[0].chunk, token);

			delta_bytes += serde_json::to_vec(&update).unwrap().len();
			full_row_bytes += serde_json::to_vec(&next).unwrap().len();

			apply(&mut current, &update);
			assert_eq!(current, next);
		}

		// O(n) delta bytes must be vastly smaller than O(n^2) full-body snapshots.
		assert!(
			delta_bytes * 3 < full_row_bytes,
			"expected >3x wire reduction from TextDelta, got delta={delta_bytes} vs full={full_row_bytes}"
		);

		// Non-monotonic edit falls back to replacing the field (or row) cleanly.
		let mut edited = current.clone();
		edited[0]["body"] = json!("completely replaced body");
		let update = patch(&current, &edited);
		apply(&mut current, &update);
		assert_eq!(current, edited);
	}

	#[test]
	fn text_delta_ignores_mismatched_offset_safely() {
		let mut value = json!([{ "id": "m1", "body": "hello" }]);
		let mismatched = Update::Patch(Patch {
			modify: vec![RowPatch {
				id: "m1".to_owned(),
				text: vec![TextDelta {
					field: "body".to_owned(),
					offset: 99,
					chunk: " world".to_owned(),
				}],
				..RowPatch::default()
			}],
			..Patch::default()
		});
		apply(&mut value, &mismatched);
		assert_eq!(value[0]["body"], json!("hello"));
	}

	#[test]
	fn all_live_frames_round_trip_through_lkw_wire_and_shrink_rows() {
		let client_frames = [
			ClientFrame::Hello {
				resume: Some(Resume {
					version: 42,
					epoch: Some("epoch-abc".into()),
					queries: vec![ResumeQuery {
						id: 1,
						query: "messages".into(),
						args: json!({ "channel": "general", "limit": 50 }),
					}],
				}),
			},
			ClientFrame::Sub {
				id: 2,
				query: "threads".into(),
				args: json!({}),
			},
			ClientFrame::Mutate {
				request: 3,
				name: "send".into(),
				args: json!({ "body": "hello" }),
				key: Some("k-1".into()),
			},
			ClientFrame::Credit { stream: 5, n: 128 },
			ClientFrame::Ping,
		];

		for frame in &client_frames {
			let bytes = encode_wire_frame(frame).unwrap();
			let decoded: ClientFrame = decode_wire_frame(&bytes).unwrap();
			assert_eq!(&decoded, frame);
		}

		let rows: Vec<Value> = (0..100)
			.map(|i| {
				json!({
					"id": format!("row-{i:04}"),
					"channel": "engineering-low-latency",
					"author": if i % 2 == 0 { "ada@example.com" } else { "grace@example.com" },
					"created_at": 1_735_500_000_u64 + i,
					"status": "delivered",
					"body": format!("Message #{i} discussing adaptive binary columnar wire frames")
				})
			})
			.collect();

		let server_frames = [
			ServerFrame::Welcome {
				connection: "live-1".into(),
				version: 100,
				heartbeat_seconds: 30,
				outdated_client: false,
				epoch: Some("epoch-xyz".into()),
			},
			ServerFrame::Transition(Transition {
				from: 10,
				to: 11,
				updates: vec![
					SubscriptionUpdate {
						id: 1,
						update: Update::Ok(Value::Array(rows)),
					},
					SubscriptionUpdate {
						id: 2,
						update: Update::Patch(Patch {
							remove: vec!["old".into()],
							modify: vec![RowPatch {
								id: "row-0001".into(),
								text: vec![TextDelta {
									field: "body".into(),
									offset: 12,
									chunk: " appended".into(),
								}],
								..RowPatch::default()
							}],
							..Patch::default()
						}),
					},
					SubscriptionUpdate {
						id: 3,
						update: Update::Err(WireError {
							status: 403,
							message: "forbidden".into(),
							code: Some("denied".into()),
							retry_after: Some(5),
						}),
					},
				],
				full: false,
			}),
			ServerFrame::Done {
				request: 3,
				ok: Some(json!({ "id": "m1" })),
				err: None,
				version: 12,
			},
			ServerFrame::Item {
				stream: 5,
				value: json!("token"),
				cursor: Some(json!(9)),
			},
			ServerFrame::End {
				stream: 5,
				reason: "done".into(),
				err: None,
			},
			ServerFrame::Reconnect { after_ms: 1500 },
			ServerFrame::Pong,
		];

		for frame in &server_frames {
			let wire = encode_wire_frame(frame).unwrap();
			let decoded: ServerFrame = decode_wire_frame(&wire).unwrap();
			assert_eq!(&decoded, frame);
		}

		// Verify LKW v1 binary frame is dramatically smaller than JSON for the 100-row transition.
		let json_bytes = serde_json::to_vec(&server_frames[1]).unwrap().len();
		let wire_bytes = encode_wire_frame(&server_frames[1]).unwrap().len();
		assert!(
			wire_bytes * 2 < json_bytes,
			"expected >2x LKW v1 reduction over JSON, got wire={wire_bytes} vs json={json_bytes}"
		);
	}

	#[test]
	fn binary_and_text_chunking_reassembles_and_enforces_bounds() {
		// Small payloads stay unchunked with zero framing overhead.
		let small = b"LKW\x01payload";
		assert_eq!(chunk_binary_frame(1, small, 64), vec![small.to_vec()]);

		// Oversized binary payload splits and reassembles cleanly.
		let payload: Vec<u8> = (0..1000).map(|i| u8::try_from(i % 251).unwrap()).collect();
		let chunks = chunk_binary_frame(7, &payload, 256);
		assert_eq!(chunks.len(), 4);

		let mut reassembler = FrameReassembler::new();
		for chunk in &chunks[..3] {
			assert_eq!(reassembler.push_binary(chunk.clone()), Reassembled::Pending);
		}
		assert_eq!(
			reassembler.push_binary(chunks[3].clone()),
			Reassembled::Complete(payload)
		);

		// UTF-8 multibyte text chunks never split a codepoint.
		let unicode = "🦀🚀✨".repeat(50);
		let text_chunks = chunk_text_frame(9, &unicode, 32);
		assert!(text_chunks.len() > 2);
		let mut text_reassembler = FrameReassembler::new();
		for chunk in &text_chunks[..text_chunks.len() - 1] {
			assert_eq!(
				text_reassembler.push_text(chunk.clone()),
				Reassembled::Pending
			);
		}
		assert_eq!(
			text_reassembler.push_text(text_chunks.last().unwrap().clone()),
			Reassembled::Complete(unicode)
		);

		// Memory cap rejects oversized reassembly.
		let mut tiny = FrameReassembler::with_limit(64);
		let big_chunks = chunk_binary_frame(11, &[42_u8; 200], 50);
		assert_eq!(
			tiny.push_binary(big_chunks[0].clone()),
			Reassembled::Pending
		);
		assert!(matches!(
			tiny.push_binary(big_chunks[1].clone()),
			Reassembled::Invalid(_)
		));
	}

	#[test]
	fn lis_reorder_patches_cheap_moves_and_keeps_lis_rows_eligible_for_deltas() {
		let make_row = |i: usize| {
			json!({
				"id": format!("r{i}"),
				"author": "ada@example.com",
				"body": format!("Row #{i:02} with enough text to allow append-only streaming deltas: ")
			})
		};
		let before_rows: Vec<Value> = (0..10).map(make_row).collect();
		let before = Value::Array(before_rows.clone());

		// Move last row to front of a 10-row list: 1 remove + 1 upsert.
		let mut front_rows = Vec::with_capacity(10);
		front_rows.push(before_rows[9].clone());
		front_rows.extend_from_slice(&before_rows[..9]);
		let to_front = Value::Array(front_rows);

		let update = patch(&before, &to_front);
		let Update::Patch(ref front_patch) = update else {
			panic!("moving 1 row to front of 10 rows must emit a Patch");
		};
		assert_eq!(front_patch.remove, ["r9"]);
		assert_eq!(front_patch.upsert.len(), 1);
		assert_eq!(front_patch.upsert[0].at, 0);
		assert!(front_patch.modify.is_empty());

		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, to_front);

		// Move first row to back of a 10-row list: 1 remove + 1 upsert.
		let mut back_rows = before_rows[1..].to_vec();
		back_rows.push(before_rows[0].clone());
		let to_back = Value::Array(back_rows);

		let update = patch(&before, &to_back);
		let Update::Patch(ref back_patch) = update else {
			panic!("moving 1 row to back of 10 rows must emit a Patch");
		};
		assert_eq!(back_patch.remove, ["r0"]);
		assert_eq!(back_patch.upsert.len(), 1);
		assert_eq!(back_patch.upsert[0].at, 9);

		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, to_back);

		// Combined reorder + delete + insert + TextDelta on a kept LIS row.
		let mut mixed_rows = vec![
			before_rows[9].clone(),
			before_rows[0].clone(),
			before_rows[1].clone(),
			before_rows[2].clone(),
			make_row(10),
			before_rows[4].clone(),
			before_rows[5].clone(),
			before_rows[6].clone(),
			before_rows[7].clone(),
			before_rows[8].clone(),
		];
		let prev_body = mixed_rows[6]["body"].as_str().unwrap().to_owned();
		mixed_rows[6]["body"] = Value::String(format!("{prev_body}appended!"));
		let mixed = Value::Array(mixed_rows);

		let update = patch(&before, &mixed);
		let Update::Patch(ref mixed_patch) = update else {
			panic!("combined reorder + edit on 10 rows must emit a Patch");
		};
		assert!(mixed_patch.remove.contains(&"r3".to_owned()));
		assert!(mixed_patch.remove.contains(&"r9".to_owned()));
		assert_eq!(mixed_patch.modify.len(), 1);
		assert_eq!(mixed_patch.modify[0].id, "r5");
		assert_eq!(mixed_patch.modify[0].text.len(), 1);
		assert_eq!(mixed_patch.modify[0].text[0].chunk, "appended!");

		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, mixed);

		// Full reversal of 3 rows is not cheaper than a snapshot, so it falls back to Ok.
		let three_before = json!([{ "id": "a" }, { "id": "b" }, { "id": "c" }]);
		let three_reversed = json!([{ "id": "c" }, { "id": "b" }, { "id": "a" }]);
		assert_eq!(
			patch(&three_before, &three_reversed),
			Update::Ok(three_reversed)
		);
	}

	/// A client from 0.5.2 ignores `modify`, so what it gets must lead to the
	/// same result without it.
	#[cfg(feature = "live")]
	#[test]
	fn whole_rows_say_the_same_change_without_modify() {
		let row = |id: usize, body: &str| json!({ "id": format!("r{id}"), "author": "ada@example.com", "body": body });
		let before: Vec<Value> = (0..10).map(|id| row(id, "First words")).collect();

		// Rows edited in place, one of them longer, one removed, one new, and
		// the last one moved to the front.
		let mut edited = before.clone();
		edited[2] = row(2, "Other words");
		edited[5]["pinned"] = json!(true);
		edited.remove(3);
		edited.insert(6, row(10, "New"));
		let mut moved = edited.clone();
		let last = moved.pop().unwrap();
		moved.insert(0, last);

		for after in [edited, moved] {
			let page = |items: &[Value], more: bool| json!({ "items": items, "end": null, "has_more": more });
			let inbox =
				|notices: &[Value], unread: usize| json!({ "notices": notices, "unread": unread });

			for (old, new) in [
				(json!(before), json!(after)),
				(page(&before, false), page(&after, true)),
				(inbox(&before, 1), inbox(&after, 2)),
			] {
				let Update::Patch(mut changes) = patch(&old, &new) else {
					panic!("expected a patch from {old} to {new}");
				};
				assert_eq!(changes.modify.len(), 2);

				changes.send_whole_rows(&new);
				assert!(changes.modify.is_empty());

				let mut applied = old.clone();
				apply(&mut applied, &Update::Patch(changes));
				assert_eq!(applied, new);
			}
		}
	}

	#[test]
	fn inbox_shaped_wrapper_object_changes_by_patch() {
		let before = json!({
			"notices": [
				{
					"id": "n2",
					"title": "Build green",
					"body": "All checks passed on main.",
					"read": false
				},
				{
					"id": "n1",
					"title": "Welcome",
					"body": "Thanks for signing in.",
					"read": true
				}
			],
			"unread": 1
		});
		let after = json!({
			"notices": [
				{
					"id": "n3",
					"title": "Deploy ready",
					"body": "Release 0.5.2 is ready.",
					"read": false
				},
				{
					"id": "n2",
					"title": "Build green",
					"body": "All checks passed on main.",
					"read": true
				},
				{
					"id": "n1",
					"title": "Welcome",
					"body": "Thanks for signing in.",
					"read": true
				}
			],
			"unread": 1
		});

		let update = patch(&before, &after);
		let Update::Patch(ref inbox_patch) = update else {
			panic!("Inbox-shaped wrapper must emit a Patch");
		};
		assert_eq!(inbox_patch.field.as_deref(), Some("notices"));
		assert!(inbox_patch.set.is_empty());

		let mut applied = before.clone();
		apply(&mut applied, &update);
		assert_eq!(applied, after);

		// Transitioning from empty notices to one notice also patches and updates unread.
		let empty = json!({ "notices": [], "unread": 0 });
		let first = json!({
			"notices": [{ "id": "n1", "title": "Hi", "read": false }],
			"unread": 1
		});
		let first_update = patch(&empty, &first);
		let Update::Patch(ref first_patch) = first_update else {
			panic!("empty-to-nonempty Inbox must emit a Patch");
		};
		assert_eq!(first_patch.field.as_deref(), Some("notices"));
		assert_eq!(first_patch.set.get("unread"), Some(&json!(1)));

		let mut applied_empty = empty;
		apply(&mut applied_empty, &first_update);
		assert_eq!(applied_empty, first);
	}

	#[test]
	fn apply_large_removals_and_modifications_reconstructs_exact_list() {
		let before_rows: Vec<Value> = (0..20)
			.map(|i| {
				json!({
					"id": format!("row-{i:02}"),
					"author": "ada@example.com",
					"channel": "engineering-low-latency",
					"body": format!("Message #{i:02} with plenty of unchanged fields for sparse patching"),
					"pinned": false
				})
			})
			.collect();
		let before = Value::Array(before_rows.clone());

		// Remove 6 rows (> 4 triggers HashSet path) and modify 4 rows (> 2 triggers HashMap path).
		let mut after_rows: Vec<Value> = before_rows
			.into_iter()
			.enumerate()
			.filter(|(i, _)| ![1, 3, 5, 7, 9, 11].contains(i))
			.map(|(_, row)| row)
			.collect();
		for row in &mut after_rows {
			let id = row["id"].as_str().unwrap();
			if matches!(id, "row-00" | "row-04" | "row-12" | "row-18") {
				row["pinned"] = json!(true);
			}
		}
		let after = Value::Array(after_rows);

		let update = patch(&before, &after);
		let Update::Patch(ref big_patch) = update else {
			panic!("expected Patch for large removals and sparse modifications");
		};
		assert_eq!(big_patch.remove.len(), 6);
		assert_eq!(big_patch.modify.len(), 4);

		let mut applied = before;
		apply(&mut applied, &update);
		assert_eq!(applied, after);
	}

	#[test]
	fn cached_wire_frames_round_trip_and_shrink_repeated_schemas() {
		let mut tx = leptoskit_wire::SchemaCache::new();
		let mut rx = leptoskit_wire::SchemaCache::new();

		let frame_one = ServerFrame::Transition(Transition {
			from: 1,
			to: 2,
			updates: vec![SubscriptionUpdate {
				id: 1,
				update: Update::Patch(Patch {
					modify: vec![RowPatch {
						id: "turn-1".into(),
						text: vec![TextDelta {
							field: "body".into(),
							offset: 64,
							chunk: "token-01 ".into(),
						}],
						..RowPatch::default()
					}],
					..Patch::default()
				}),
			}],
			full: false,
		});
		let frame_two = ServerFrame::Transition(Transition {
			from: 2,
			to: 3,
			updates: vec![SubscriptionUpdate {
				id: 1,
				update: Update::Patch(Patch {
					modify: vec![RowPatch {
						id: "turn-1".into(),
						text: vec![TextDelta {
							field: "body".into(),
							offset: 73,
							chunk: "token-02 ".into(),
						}],
						..RowPatch::default()
					}],
					..Patch::default()
				}),
			}],
			full: false,
		});

		assert_eq!(
			json_encoded_len(&frame_one).unwrap(),
			serde_json::to_vec(&frame_one).unwrap().len()
		);

		let first_bytes = encode_wire_frame_cached(&mut tx, &frame_one).unwrap();
		let second_bytes = encode_wire_frame_cached(&mut tx, &frame_two).unwrap();
		assert!(
			second_bytes.len() < first_bytes.len(),
			"expected cached second frame ({} B) < first self-describing frame ({} B)",
			second_bytes.len(),
			first_bytes.len()
		);

		let decoded_one: ServerFrame = decode_wire_frame_cached(&mut rx, &first_bytes).unwrap();
		let decoded_two: ServerFrame = decode_wire_frame_cached(&mut rx, &second_bytes).unwrap();
		assert_eq!(decoded_one, frame_one);
		assert_eq!(decoded_two, frame_two);
	}
}
