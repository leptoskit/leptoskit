//! <!-- {=devtools_protocolSummary|trim|linePrefix:"//! ":true} -->
//!
//! It has no platform code: the browser, native host, guest, and front end all speak the
//! same protocol. A version mismatch is refused and both versions are named.
//!
//! <!-- {/devtools_protocolSummary} -->
//!
//! The types here are serde only, with no platform code. A web agent, a native
//! host, a native guest, the local hub, the hub page, and the MCP tools all
//! speak the same messages.
//!
//! Every session starts with a [`Hello`] that names the app, the platform, the
//! capabilities the session can feed, and the [`PROTOCOL_VERSION`] it speaks. A
//! hub refuses a session on another version with a [`VersionMismatch`] that
//! names both versions.
//!
//! The hub mirrors each session into a [`SessionView`] and streams every
//! [`Change`] to front ends, which apply the same events to their own copy.

mod mirror;

use std::collections::BTreeSet;

pub use mirror::Change;
pub use mirror::HISTORY;
pub use mirror::SessionState;
pub use mirror::SessionView;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;

/// The version of the messages in this crate.
///
/// The hub and every agent change together: a session on another version is
/// refused rather than translated.
pub const PROTOCOL_VERSION: u32 = 1;

/// The largest value an event or command carries before it is truncated.
pub const MAX_VALUE_BYTES: usize = 64 * 1024;

/// The environment variable that gives a native app `leptoskit dev`
/// launched the hub's URL: directly on a desktop, and through
/// `SIMCTL_CHILD_` in the iOS Simulator. Only debug hosts built with the
/// `devtools` feature read it.
pub const HUB_ENV: &str = "LEPTOSKIT_DEVTOOLS";

/// The app name a native session reports, beside [`HUB_ENV`]. It is the
/// client crate's name, which the app's web session reports too, so the hub
/// shows both under one app.
pub const APP_ENV: &str = "LEPTOSKIT_DEVTOOLS_APP";

/// The Android intent extra that carries [`HUB_ENV`]'s value.
pub const HUB_EXTRA: &str = "leptoskit.devtools";

/// The Android intent extra that carries [`APP_ENV`]'s value.
pub const APP_EXTRA: &str = "leptoskit.devtools_app";

pub mod sink;

/// One live agent session.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
	/// A session id from anything string-like.
	#[must_use]
	pub fn new(id: impl Into<String>) -> Self {
		Self(id.into())
	}

	/// The id as a string.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

/// A node's identity inside one session.
///
/// It is the surface `NodeId` on native and the path on the web, so it is only
/// meaningful to the session that sent it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NodeRef {
	/// A native surface's numeric node id.
	Native(u64),
	/// A web element's path.
	Web(String),
}

/// The cross-platform key that survives a tree rebuild.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MatchKey(pub String);

impl MatchKey {
	/// A match key from anything string-like.
	#[must_use]
	pub fn new(key: impl Into<String>) -> Self {
		Self(key.into())
	}

	/// The key as a string.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

/// Where a node was created in the app's source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceLocation {
	/// The file, relative to the project root when possible.
	pub file: String,
	/// The one-based line.
	pub line: u32,
	/// The one-based column.
	pub column: u32,
}

/// The platform a session comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
	/// The web, through leptos.
	Web,
	/// A macOS app.
	Macos,
	/// An iOS app or simulator.
	Ios,
	/// An Android app or emulator.
	Android,
	/// A Windows app.
	Windows,
	/// A Linux app.
	Linux,
	/// A HarmonyOS app.
	Harmonyos,
	/// The terminal.
	Tui,
	/// A browser extension page or worker.
	Extension,
}

/// What a session can feed the hub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
	/// The element tree and node details.
	Tree,
	/// Style explanations.
	Styles,
	/// Commits and their timings.
	Commits,
	/// Query cache state.
	Queries,
	/// Mutation state.
	Mutations,
	/// Form state.
	Forms,
	/// Named app state.
	State,
	/// Plugin bridge calls.
	Calls,
	/// Server rpc attempts.
	Rpc,
	/// Commit profiling.
	Profiling,
	/// Picking a node in the app.
	Picking,
	/// Navigating the app.
	Navigation,
	/// Editing a value through the app's codec.
	Editing,
	/// Live causal reactive graph, why-rendered traces, cycles, disposal
	/// forensics, and zero-PII flight recorder breadcrumbs.
	ReactiveGraph,
	/// Outlining several elements at once, each with a label.
	Annotations,
	/// Showing a [`Panel`] over the app.
	Panel,
}

/// The first message of a session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
	/// The app's package name.
	pub app: String,
	/// The platform the session runs on.
	pub platform: Platform,
	/// A device or simulator name, when there is one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub device: Option<String>,
	/// The [`PROTOCOL_VERSION`] the agent speaks.
	pub protocol: u32,
	/// What this session can feed and accept.
	pub capabilities: BTreeSet<Capability>,
}

impl Hello {
	/// A hello for the current protocol version.
	#[must_use]
	pub fn new(
		app: impl Into<String>,
		platform: Platform,
		device: Option<String>,
		capabilities: impl IntoIterator<Item = Capability>,
	) -> Self {
		Self {
			app: app.into(),
			platform,
			device,
			protocol: PROTOCOL_VERSION,
			capabilities: capabilities.into_iter().collect(),
		}
	}

	/// Refuse a session on another protocol version.
	///
	/// # Errors
	///
	/// When this hello's version is not [`PROTOCOL_VERSION`].
	pub fn check_protocol(&self) -> Result<(), VersionMismatch> {
		check_protocol(self.protocol)
	}

	/// Whether the session can feed or accept `capability`.
	#[must_use]
	pub fn has(&self, capability: Capability) -> bool {
		self.capabilities.contains(&capability)
	}
}

/// A session the hub knows about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
	/// The hub-assigned session id.
	pub id: SessionId,
	/// What the agent said when it opened the session.
	pub hello: Hello,
	/// When the session opened, in milliseconds since the Unix epoch.
	pub connected_at_ms: u64,
	/// When the hub last heard from the agent, in milliseconds since the Unix
	/// epoch.
	pub last_seen_ms: u64,
}

/// A refused protocol version, naming both sides.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("devtools protocol {client} is not supported; the hub speaks {hub}")]
pub struct VersionMismatch {
	/// The version the agent offered.
	pub client: u32,
	/// The version the hub speaks.
	pub hub: u32,
}

/// Refuse a client protocol version other than [`PROTOCOL_VERSION`].
///
/// # Errors
///
/// When `client` is not [`PROTOCOL_VERSION`].
pub fn check_protocol(client: u32) -> Result<(), VersionMismatch> {
	if client == PROTOCOL_VERSION {
		Ok(())
	} else {
		Err(VersionMismatch {
			client,
			hub: PROTOCOL_VERSION,
		})
	}
}

/// A rectangle in viewport space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
	/// The left edge.
	pub x: f32,
	/// The top edge.
	pub y: f32,
	/// The width.
	pub width: f32,
	/// The height.
	pub height: f32,
}

/// One element in a session's tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
	/// The session-local id.
	pub id: NodeRef,
	/// The cross-platform key.
	pub key: MatchKey,
	/// The parent, when the node is not the root.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub parent: Option<NodeRef>,
	/// The component or widget kind, such as `View` or `Text`.
	pub kind: String,
	/// Where the node was created, when source locations are on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub source: Option<SourceLocation>,
	/// The `#[component]` whose body created the node, when it has one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
	/// The node's frame, when it has one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub frame: Option<Frame>,
	/// The active Tailwind classes.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub classes: Vec<String>,
	/// The text a text node shows, or the words on a control, such as a
	/// button's.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
	/// The children, in order.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub children: Vec<NodeRef>,
	/// The active classes with the declarations each resolved to, when the
	/// session can explain its styles.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub styles: Vec<StyleRule>,
}

/// One active Tailwind class and what it resolved to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleRule {
	/// The class token, such as `md:p-4`.
	pub class: String,
	/// The declarations, in CSS syntax.
	pub declarations: String,
	/// The conditions that made the class active, such as `dark` or
	/// `min-width: 768px`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub variant: Option<String>,
}

/// A whole tree, sent with a snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tree {
	/// The root node.
	pub root: NodeRef,
	/// Every node, in depth-first order.
	pub nodes: Vec<Node>,
}

/// One change to a tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TreeOp {
	/// Add a node.
	Insert {
		/// The node to add.
		node: Node,
	},
	/// Replace a node's details.
	Update {
		/// The node's new details.
		node: Node,
	},
	/// Remove a node and its subtree.
	Remove {
		/// The node to remove.
		id: NodeRef,
	},
}

/// A batch of tree changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreePatch {
	/// The changes, in the order to apply them.
	pub ops: Vec<TreeOp>,
}

/// One commit the surface applied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
	/// A session-local sequence number.
	pub seq: u64,
	/// When the commit started, in milliseconds since the session opened.
	pub at_ms: u64,
	/// How many mutations the commit applied.
	pub mutations: usize,
	/// The time spent in layout, while profiling is on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub layout_us: Option<u64>,
	/// The time spent applying the backend batches, while profiling is on.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub apply_us: Option<u64>,
}

/// A value with the Rust type it came from.
///
/// Values larger than [`MAX_VALUE_BYTES`] are replaced with a truncation
/// marker, so a large query response cannot stall the hub or a browser tab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Value {
	/// The Rust type's name, such as `Vec<Clip>`.
	pub type_name: String,
	/// The JSON encoding of the value.
	pub json: serde_json::Value,
	/// Whether the value was replaced with a truncation marker.
	pub truncated: bool,
}

impl Value {
	/// A value from JSON, truncated when it is over [`MAX_VALUE_BYTES`].
	#[must_use]
	pub fn from_json(type_name: impl Into<String>, json: serde_json::Value) -> Self {
		let bytes = json.to_string().len();

		if bytes > MAX_VALUE_BYTES {
			Self {
				type_name: type_name.into(),
				json: serde_json::json!({ "truncated": true, "bytes": bytes }),
				truncated: true,
			}
		} else {
			Self {
				type_name: type_name.into(),
				json,
				truncated: false,
			}
		}
	}

	/// A value from anything serializable.
	///
	/// # Errors
	///
	/// When the value cannot be serialized.
	pub fn from_serializable<T: Serialize>(
		type_name: impl Into<String>,
		value: &T,
	) -> serde_json::Result<Self> {
		Ok(Self::from_json(type_name, serde_json::to_value(value)?))
	}
}

/// One named value, for the data panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedValue {
	/// The query key, form name, state name, or mutation key.
	pub name: String,
	/// The value.
	pub value: Value,
}

/// One plugin bridge call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRecord {
	/// A session-local id.
	pub id: u64,
	/// The plugin's name.
	pub plugin: String,
	/// The method called.
	pub method: String,
	/// When the call started, in milliseconds since the session opened.
	pub started_ms: u64,
	/// When the host picked the call up to run it, when it has.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub running_ms: Option<u64>,
	/// When the call finished, when it has: answered, or cancelled.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub finished_ms: Option<u64>,
	/// When the app read the answer, when it has.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub taken_ms: Option<u64>,
	/// When the host answered a call that had already been cancelled. The
	/// answer was dropped; this shows native work that outlived its caller.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub completed_late_ms: Option<u64>,
	/// How the call ended.
	pub status: CallStatus,
	/// The size of the call's arguments.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub request_bytes: Option<u64>,
	/// The size of the call's answer, when it answered successfully.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub response_bytes: Option<u64>,
	/// How the call failed, when it answered with an error, such as
	/// "permission denied".
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

/// How a plugin call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallStatus {
	/// Still running.
	Pending,
	/// Answered successfully.
	Ok,
	/// Answered with an error.
	Error,
	/// Cancelled before it answered.
	Cancelled,
}

/// One server rpc attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcAttempt {
	/// A session-local id.
	pub id: u64,
	/// The server function's name.
	pub function: String,
	/// The one-based attempt number.
	pub attempt: u32,
	/// When the attempt started, in milliseconds since the session opened.
	pub started_ms: u64,
	/// When the attempt finished, when it has.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub finished_ms: Option<u64>,
	/// The error class, when it failed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub error: Option<String>,
}

/// One reactive node (signal, memo, effect, trigger, store, owner) in the live
/// reactive graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveNodeSnapshot {
	/// Stable node id.
	pub id: u64,
	/// Node kind (`signal`, `memo`, `effect`, `trigger`, `owner`, `store`, …).
	pub kind: String,
	/// Source site where this node was created, when captured.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub defined_at: Option<SourceLocation>,
	/// Owning reactive scope id, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub owner: Option<u64>,
	/// Whether the node is still alive (not disposed).
	pub alive: bool,
	/// Total number of times this memo or effect has executed.
	#[serde(default)]
	pub run_count: u64,
	/// Last transaction id in which this node ran, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_run_tx: Option<u64>,
	/// Duration of the last execution in nanoseconds, if measured.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub last_duration_ns: Option<u64>,
}

/// One live subscription edge (`source -> subscriber`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReactiveEdgeSnapshot {
	/// Upstream signal, trigger, or memo.
	pub source: u64,
	/// Downstream memo, effect, or renderer binding.
	pub subscriber: u64,
}

/// One recorded memo/effect execution with causal provenance ("why did this
/// run?").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveExecutionSnapshot {
	/// Node that executed.
	pub node: u64,
	/// Transaction id that caused this execution.
	pub tx: u64,
	/// Triggering signal/trigger id written in `tx`, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trigger: Option<u64>,
	/// Exact `file:line:col` of the write that started `tx`, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub trigger_location: Option<SourceLocation>,
	/// Whether this node produced a changed output.
	pub changed: bool,
	/// Execution duration in nanoseconds.
	pub duration_ns: u64,
}

/// One step in a detected reactive cycle or infinite effect loop.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveCycleStepSnapshot {
	/// Participating node id.
	pub node: u64,
	/// Node kind.
	pub kind: String,
	/// Source site where the node was defined, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub defined_at: Option<SourceLocation>,
}

/// Causal provenance of a reactive node disposal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveDisposalSnapshot {
	/// Disposed node id.
	pub node: u64,
	/// Node kind.
	pub kind: String,
	/// Where the node was created.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub created_at: Option<SourceLocation>,
	/// Owner that disposed this node, when known.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub owner: Option<u64>,
	/// Where that owner was created.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub owner_defined_at: Option<SourceLocation>,
	/// Transaction active at disposal time.
	pub disposed_tx: u64,
	/// Source location that triggered disposal.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub disposed_at: Option<SourceLocation>,
}

/// Forensic report for an access to a disposed reactive handle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveUseAfterDisposeSnapshot {
	/// Disposed node that was accessed.
	pub node: u64,
	/// Node kind.
	pub kind: String,
	/// Attempted operation (`get`, `set`, `update`, …).
	pub operation: String,
	/// Source location where the invalid access happened.
	pub access_at: SourceLocation,
	/// Active subscriber (effect/memo) at the access site, if any.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub active_subscriber: Option<u64>,
	/// Original disposal provenance, when retained in the tombstone buffer.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub disposal: Option<ReactiveDisposalSnapshot>,
}

/// One zero-PII breadcrumb from the bounded production flight recorder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlightEventSnapshot {
	/// Monotonic sequence number.
	pub seq: u64,
	/// Transaction id active at recording time.
	pub tx: u64,
	/// Event category (`signal_set`, `memo_run`, `effect_run`, `route_change`, …).
	pub kind: String,
	/// Optional reactive node id.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub node: Option<u64>,
	/// Compact deduplicated site id.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub site_id: Option<u32>,
	/// Symbolicated source site, when available.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub location: Option<SourceLocation>,
	/// Low-cardinality static tag (never PII or user values).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub tag: Option<String>,
}

/// Complete live reactive graph snapshot and zero-PII causal flight recorder
/// trail for agentic debugging.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactiveGraphSnapshot {
	/// Known reactive nodes (alive and recently disposed).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub nodes: Vec<ReactiveNodeSnapshot>,
	/// Active subscription edges (`source -> subscriber`).
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub edges: Vec<ReactiveEdgeSnapshot>,
	/// Recent memo/effect executions with causal triggers.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub recent_executions: Vec<ReactiveExecutionSnapshot>,
	/// Detected reactive cycles or infinite effect loops.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub cycles: Vec<Vec<ReactiveCycleStepSnapshot>>,
	/// Recorded node disposals with provenance.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub disposals: Vec<ReactiveDisposalSnapshot>,
	/// Recorded use-after-dispose violations with full forensic provenance.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub use_after_disposes: Vec<ReactiveUseAfterDisposeSnapshot>,
	/// Recent zero-PII flight recorder breadcrumbs in chronological order.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub flight_events: Vec<FlightEventSnapshot>,
}

/// A snapshot of everything a session can show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
	/// The whole tree.
	pub tree: Tree,
	/// The current route, when the app has one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub route: Option<String>,
	/// The current queries.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub queries: Vec<NamedValue>,
	/// The current mutations.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub mutations: Vec<NamedValue>,
	/// The current forms.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub forms: Vec<NamedValue>,
	/// The current named state.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub state: Vec<NamedValue>,
	/// The latest bridge calls.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub calls: Vec<CallRecord>,
	/// The latest rpc attempts.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub rpc: Vec<RpcAttempt>,
	/// The live causal reactive graph and flight recorder trail, when captured.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reactive_graph: Option<Box<ReactiveGraphSnapshot>>,
}

/// An event an agent sends to the hub.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
	/// Everything the session can show.
	Snapshot {
		/// The snapshot.
		snapshot: Snapshot,
	},
	/// A batch of tree changes.
	TreePatch {
		/// The changes.
		patch: TreePatch,
	},
	/// A commit the surface applied.
	Commit {
		/// The commit.
		commit: Commit,
	},
	/// The app navigated.
	RouteChanged {
		/// The new route.
		route: String,
	},
	/// A query changed.
	QueryChanged {
		/// The query key.
		key: String,
		/// The query's new value.
		value: Value,
	},
	/// A mutation changed.
	MutationChanged {
		/// The mutation key.
		key: String,
		/// The mutation's new value.
		value: Value,
	},
	/// A form changed.
	FormChanged {
		/// The form's name.
		name: String,
		/// The form's values.
		value: Value,
	},
	/// Named state changed.
	StateChanged {
		/// The state's name.
		name: String,
		/// The state's new value.
		value: Value,
	},
	/// A plugin call changed.
	Call {
		/// The call.
		call: CallRecord,
	},
	/// A server rpc attempt changed.
	RpcAttempt {
		/// The attempt.
		attempt: RpcAttempt,
	},
	/// The app picked a node.
	Picked {
		/// The picked node.
		node: NodeRef,
		/// The picked node's match key.
		key: MatchKey,
	},
	/// Somebody pressed a button of the [`Panel`].
	Pressed {
		/// The button's id.
		button: String,
		/// What they wrote in the panel's field, if it has one.
		#[serde(default, skip_serializing_if = "String::is_empty")]
		text: String,
	},
	/// Updated causal reactive graph and flight recorder snapshot.
	ReactiveGraph {
		/// The reactive graph snapshot.
		graph: Box<ReactiveGraphSnapshot>,
	},
}

/// An element to outline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
	/// The element's key.
	pub key: MatchKey,
	/// A few words shown beside it.
	pub label: String,
	/// What the outline means.
	pub tone: Tone,
}

/// What an outline means, which gives it its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
	/// Look here.
	Look,
	/// This is new.
	Added,
	/// This is gone in the other version.
	Removed,
	/// This looks, reads, or sits differently.
	Changed,
}

/// A card an app shows over itself, for whoever holds the phone.
///
/// The hub decides everything on it, and an app only draws it and says what
/// was pressed. An installed app then shows what a newer hub has to say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
	/// A few words above the title, such as `Step 2 of 3`. They are all that
	/// is left when the panel is folded away.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub caption: String,
	/// What it is about, in one line.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub title: String,
	/// More about it. Each line is a paragraph.
	#[serde(skip_serializing_if = "String::is_empty")]
	pub text: String,
	/// A switch between a few things, of which one stands out.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub choices: Vec<PanelButton>,
	/// The words an empty field shows, when there is something to write.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub field: Option<String>,
	/// What to press, in reading order.
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub buttons: Vec<PanelButton>,
}

/// A button of a [`Panel`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelButton {
	/// The name [`Event::Pressed`] uses.
	pub id: String,
	/// The words on it.
	pub label: String,
	/// Whether it stands out: the choice that is on, or the button to press
	/// next.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub strong: bool,
}

/// A command the hub sends to an agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
	/// Select a node in the app.
	Select {
		/// The node to select.
		node: NodeRef,
		/// Its match key.
		key: MatchKey,
	},
	/// Highlight every node with a match key.
	Highlight {
		/// The match key.
		key: MatchKey,
	},
	/// Outline elements and label them, in place of the ones outlined before.
	/// An empty list removes them all. Only a session with
	/// [`Capability::Annotations`] understands it.
	Annotate {
		/// The elements.
		annotations: Vec<Annotation>,
	},
	/// Show a panel over the app in place of the one before, or none. Only a
	/// session with [`Capability::Panel`] understands it.
	Panel {
		/// The panel.
		#[serde(default, skip_serializing_if = "Option::is_none")]
		panel: Option<Panel>,
	},
	/// Turn picking on or off.
	Pick {
		/// Whether picking is on.
		on: bool,
	},
	/// Replace a node's classes.
	SetClasses {
		/// The node to change.
		node: NodeRef,
		/// The classes to set.
		classes: Vec<String>,
	},
	/// Navigate the app.
	Navigate {
		/// The href to open.
		href: String,
	},
	/// Invalidate a query.
	InvalidateQuery {
		/// The query key.
		key: String,
	},
	/// Refetch a query.
	RefetchQuery {
		/// The query key.
		key: String,
	},
	/// Replace a query's data.
	SetQueryData {
		/// The query key.
		key: String,
		/// The new value.
		value: Value,
	},
	/// Set named state.
	SetState {
		/// The state's name.
		name: String,
		/// The new value.
		value: Value,
	},
	/// Start recording commit timings.
	StartProfiling,
	/// Stop recording commit timings.
	StopProfiling,
	/// Send a fresh snapshot.
	RequestSnapshot,
	/// Send a fresh reactive graph and flight recorder snapshot.
	InspectReactiveGraph,
}

#[cfg(test)]
mod tests {
	use super::*;

	fn node(id: u64, key: &str) -> Node {
		Node {
			id: NodeRef::Native(id),
			key: MatchKey::new(key),
			parent: None,
			kind: "View".into(),
			source: Some(SourceLocation {
				file: "src/lib.rs".into(),
				line: 12,
				column: 3,
			}),
			frame: Some(Frame {
				x: 0.0,
				y: 0.0,
				width: 120.0,
				height: 44.0,
			}),
			classes: vec!["gap-2".into()],
			text: None,
			children: Vec::new(),
			component: None,
			styles: vec![StyleRule {
				class: "gap-2".into(),
				declarations: "gap:0.5rem;".into(),
				variant: None,
			}],
		}
	}

	fn snapshot() -> Snapshot {
		let tree = Tree {
			root: NodeRef::Native(1),
			nodes: vec![node(1, "root"), node(2, "row")],
		};
		Snapshot {
			tree,
			route: Some("/clips".into()),
			queries: vec![NamedValue {
				name: "clips".into(),
				value: Value::from_json("Vec<Clip>", serde_json::json!([{"id": 1}])),
			}],
			mutations: Vec::new(),
			forms: Vec::new(),
			state: Vec::new(),
			calls: vec![CallRecord {
				id: 1,
				plugin: "clipboard".into(),
				method: "read".into(),
				started_ms: 10,
				running_ms: Some(12),
				finished_ms: Some(20),
				taken_ms: Some(21),
				completed_late_ms: None,
				status: CallStatus::Ok,
				request_bytes: Some(4),
				response_bytes: Some(128),
				error: None,
			}],
			rpc: vec![RpcAttempt {
				id: 1,
				function: "clips".into(),
				attempt: 1,
				started_ms: 10,
				finished_ms: Some(30),
				error: None,
			}],
			reactive_graph: None,
		}
	}

	#[test]
	fn every_event_round_trips() {
		let events = vec![
			Event::Snapshot {
				snapshot: snapshot(),
			},
			Event::TreePatch {
				patch: TreePatch {
					ops: vec![TreeOp::Insert {
						node: node(3, "new"),
					}],
				},
			},
			Event::Commit {
				commit: Commit {
					seq: 1,
					at_ms: 40,
					mutations: 3,
					layout_us: Some(12),
					apply_us: Some(8),
				},
			},
			Event::RouteChanged {
				route: "/reading".into(),
			},
			Event::QueryChanged {
				key: "clips".into(),
				value: Value::from_json("Vec<Clip>", serde_json::json!([])),
			},
			Event::MutationChanged {
				key: "save".into(),
				value: Value::from_json("bool", serde_json::json!(true)),
			},
			Event::FormChanged {
				name: "signup".into(),
				value: Value::from_json("Form", serde_json::json!({"email": "a@b.c"})),
			},
			Event::StateChanged {
				name: "cart.count".into(),
				value: Value::from_json("usize", serde_json::json!(2)),
			},
			Event::Call {
				call: CallRecord {
					id: 2,
					plugin: "notifications".into(),
					method: "show".into(),
					started_ms: 50,
					running_ms: None,
					finished_ms: None,
					taken_ms: None,
					completed_late_ms: None,
					status: CallStatus::Pending,
					request_bytes: None,
					response_bytes: None,
					error: None,
				},
			},
			Event::RpcAttempt {
				attempt: RpcAttempt {
					id: 2,
					function: "clips".into(),
					attempt: 1,
					started_ms: 50,
					finished_ms: None,
					error: Some("offline".into()),
				},
			},
			Event::Picked {
				node: NodeRef::Native(2),
				key: MatchKey::new("row"),
			},
			Event::ReactiveGraph {
				graph: Box::new(ReactiveGraphSnapshot {
					nodes: vec![ReactiveNodeSnapshot {
						id: 1,
						kind: "signal".into(),
						defined_at: Some(SourceLocation {
							file: "src/app.rs".into(),
							line: 10,
							column: 5,
						}),
						owner: Some(1),
						alive: true,
						run_count: 0,
						last_run_tx: None,
						last_duration_ns: None,
					}],
					edges: vec![ReactiveEdgeSnapshot {
						source: 1,
						subscriber: 2,
					}],
					recent_executions: vec![ReactiveExecutionSnapshot {
						node: 2,
						tx: 3,
						trigger: Some(1),
						trigger_location: Some(SourceLocation {
							file: "src/app.rs".into(),
							line: 25,
							column: 9,
						}),
						changed: true,
						duration_ns: 450,
					}],
					cycles: Vec::new(),
					disposals: Vec::new(),
					use_after_disposes: Vec::new(),
					flight_events: vec![FlightEventSnapshot {
						seq: 1,
						tx: 3,
						kind: "signal_set".into(),
						node: Some(1),
						site_id: Some(1),
						location: Some(SourceLocation {
							file: "src/app.rs".into(),
							line: 25,
							column: 9,
						}),
						tag: None,
					}],
				}),
			},
		];

		for event in events {
			let json = serde_json::to_value(&event).unwrap();
			assert_eq!(serde_json::from_value::<Event>(json).unwrap(), event);
		}
	}

	#[test]
	fn call_records_without_timings_or_sizes_still_parse() {
		let call: CallRecord = serde_json::from_value(serde_json::json!({
			"id": 3,
			"plugin": "clipboard",
			"method": "read",
			"started_ms": 5,
			"status": "cancelled",
		}))
		.unwrap();
		assert_eq!(call.running_ms, None);
		assert_eq!(call.taken_ms, None);
		assert_eq!(call.completed_late_ms, None);
		assert_eq!(call.request_bytes, None);
		assert_eq!(call.response_bytes, None);
		assert_eq!(call.status, CallStatus::Cancelled);
	}

	#[test]
	fn every_command_round_trips() {
		let commands = vec![
			Command::Select {
				node: NodeRef::Native(1),
				key: MatchKey::new("root"),
			},
			Command::Highlight {
				key: MatchKey::new("root"),
			},
			Command::Pick { on: true },
			Command::Annotate {
				annotations: vec![Annotation {
					key: MatchKey::new("root"),
					label: "New".into(),
					tone: Tone::Added,
				}],
			},
			Command::Panel { panel: None },
			Command::Panel {
				panel: Some(Panel {
					caption: "Step 1 of 2".into(),
					title: "The new button".into(),
					choices: vec![PanelButton {
						id: "after".into(),
						label: "After".into(),
						strong: true,
					}],
					field: Some("What should be different?".into()),
					..Panel::default()
				}),
			},
			Command::SetClasses {
				node: NodeRef::Web("body/div[1]".into()),
				classes: vec!["p-4".into()],
			},
			Command::Navigate {
				href: "/clips".into(),
			},
			Command::InvalidateQuery {
				key: "clips".into(),
			},
			Command::RefetchQuery {
				key: "clips".into(),
			},
			Command::SetQueryData {
				key: "clips".into(),
				value: Value::from_json("Vec<Clip>", serde_json::json!([])),
			},
			Command::SetState {
				name: "cart.count".into(),
				value: Value::from_json("usize", serde_json::json!(3)),
			},
			Command::StartProfiling,
			Command::StopProfiling,
			Command::RequestSnapshot,
			Command::InspectReactiveGraph,
		];

		for command in commands {
			let json = serde_json::to_value(&command).unwrap();
			assert_eq!(serde_json::from_value::<Command>(json).unwrap(), command);
		}
	}

	#[test]
	fn a_hello_round_trips_and_checks_its_version() {
		let hello = Hello::new(
			"commonplace",
			Platform::Ios,
			Some("iPhone 17".into()),
			[Capability::Tree, Capability::Queries, Capability::Picking],
		);
		let json = serde_json::to_value(&hello).unwrap();
		let decoded: Hello = serde_json::from_value(json).unwrap();
		assert_eq!(decoded, hello);
		assert!(decoded.has(Capability::Queries));
		assert!(!decoded.has(Capability::Calls));
		assert_eq!(decoded.check_protocol(), Ok(()));
	}

	#[test]
	fn a_version_mismatch_names_both_versions() {
		let error = check_protocol(PROTOCOL_VERSION + 1).unwrap_err();
		assert_eq!(error.client, PROTOCOL_VERSION + 1);
		assert_eq!(error.hub, PROTOCOL_VERSION);
		let message = error.to_string();
		assert!(message.contains(&(PROTOCOL_VERSION + 1).to_string()));
		assert!(message.contains(&PROTOCOL_VERSION.to_string()));

		let hello = Hello {
			app: "app".into(),
			platform: Platform::Web,
			device: None,
			protocol: 99,
			capabilities: BTreeSet::new(),
		};
		assert_eq!(hello.check_protocol().unwrap_err().client, 99);
	}

	#[test]
	fn large_values_are_truncated_with_a_marker() {
		let big = "x".repeat(MAX_VALUE_BYTES + 1);
		let value = Value::from_json("String", serde_json::json!(big));
		assert!(value.truncated);
		assert_eq!(value.json["truncated"], true);
		assert!(value.json["bytes"].as_u64().unwrap() > MAX_VALUE_BYTES as u64);
	}

	#[test]
	fn small_values_are_kept_as_they_are() {
		let value = Value::from_json("Vec<Clip>", serde_json::json!([{"id": 1}]));
		assert!(!value.truncated);
		assert_eq!(value.json, serde_json::json!([{"id": 1}]));
	}

	#[test]
	fn tree_patches_carry_each_operation() {
		let patch = TreePatch {
			ops: vec![
				TreeOp::Insert {
					node: node(3, "new"),
				},
				TreeOp::Update {
					node: node(3, "new"),
				},
				TreeOp::Remove {
					id: NodeRef::Native(3),
				},
			],
		};
		let json = serde_json::to_value(&patch).unwrap();
		assert_eq!(serde_json::from_value::<TreePatch>(json).unwrap(), patch);
	}

	#[test]
	fn node_refs_are_numbers_or_paths() {
		assert_eq!(
			serde_json::to_value(NodeRef::Native(7)).unwrap(),
			serde_json::json!(7)
		);
		assert_eq!(
			serde_json::to_value(NodeRef::Web("body/div".into())).unwrap(),
			serde_json::json!("body/div")
		);
	}
}
