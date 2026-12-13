//! First-class reactive graph observer hooks, causal queries, and forensic
//! reports.
//!
//! When no observer is installed, each instrumentation point checks a single
//! `Relaxed` atomic flag (`OBSERVER_ACTIVE`), imposing near-zero overhead on
//! hot paths. Installing [`GraphRecorder`] (or a custom [`Observer`]) captures
//! every node lifecycle event, dependency edge, transaction, causal render
//! chain ("why did this run?"), cycle report, and use-after-dispose provenance.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::fmt;
use std::panic::Location;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use crate::id::NodeId;
use crate::id::NodeKind;
use crate::id::OwnerId;
use crate::id::SourceSite;
use crate::id::TxId;
use crate::sync::RwLock;

/// Fast-path gate: false whenever no observer is installed.
static OBSERVER_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Process-wide observer slot.
static OBSERVER: RwLock<Option<Arc<dyn Observer>>> = RwLock::new(None);

/// Maximum number of recent execution records retained by [`GraphRecorder`].
const MAX_EXECUTION_HISTORY: usize = 512;

/// One step in a detected reactive cycle or infinite effect loop.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CycleStep {
	/// The node participating in the cycle.
	pub node: NodeId,
	/// The kind of node.
	pub kind: NodeKind,
	/// Source location where the node was defined, if known.
	pub defined_at: Option<SourceSite>,
}

/// Complete causal provenance recorded when an arena-owned node is disposed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DisposalRecord {
	/// Disposed node id.
	pub node: NodeId,
	/// Disposed node kind.
	pub kind: NodeKind,
	/// Where the node was created.
	pub created_at: Option<SourceSite>,
	/// The owner that owned this node.
	pub owner: Option<OwnerId>,
	/// Where that owner was created.
	pub owner_defined_at: Option<SourceSite>,
	/// Transaction active when the disposal happened.
	pub disposed_tx: TxId,
	/// Source location that triggered the disposal (e.g., `Owner::cleanup`,
	/// `Dispose::dispose`, or a reactive rebuild).
	pub disposed_at: Option<SourceSite>,
}

/// Actionable forensic report emitted when code accesses a disposed node.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UseAfterDisposeReport {
	/// The disposed node that was accessed.
	pub node: NodeId,
	/// The kind of node accessed.
	pub kind: NodeKind,
	/// Operation attempted (`"read"`, `"write"`, `"update"`, `"read_value"`,
	/// etc.).
	pub operation: String,
	/// Source location where the invalid access occurred.
	pub access_at: SourceSite,
	/// Currently executing subscriber (effect/memo), if the access happened
	/// inside one.
	pub active_subscriber: Option<NodeId>,
	/// Recorded disposal provenance, if the tombstone is still in the buffer.
	pub disposal: Option<DisposalRecord>,
}

impl fmt::Display for UseAfterDisposeReport {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		writeln!(
			f,
			"use-after-dispose: {} on {} ({})",
			self.operation, self.kind, self.node
		)?;
		writeln!(f, "  accessed at: {}", self.access_at)?;

		if let Some(sub) = self.active_subscriber {
			writeln!(f, "  inside node: {sub}")?;
		}

		if let Some(disposal) = &self.disposal {
			if let Some(created) = &disposal.created_at {
				writeln!(f, "  created at:  {created}")?;
			}

			if let Some(owner) = disposal.owner {
				match &disposal.owner_defined_at {
					Some(loc) => writeln!(f, "  owned by:    {owner} (created at {loc})")?,
					None => writeln!(f, "  owned by:    {owner}")?,
				}
			}

			match &disposal.disposed_at {
				Some(loc) => writeln!(f, "  disposed at: {loc} ({})", disposal.disposed_tx)?,
				None => writeln!(f, "  disposed at: {}", disposal.disposed_tx)?,
			}
		} else {
			writeln!(f, "  disposal:    tombstone evicted or never registered")?;
		}

		Ok(())
	}
}

/// Process-wide observer receiving structured reactive graph events.
///
/// Implementations must be non-blocking and must never recursively mutate
/// reactive signals from inside callbacks.
pub trait Observer: Send + Sync + 'static {
	/// A reactive node or owner was created.
	fn created(
		&self,
		_node: NodeId,
		_kind: NodeKind,
		_defined_at: Option<&'static Location<'static>>,
		_owner: Option<OwnerId>,
	) {
	}

	/// A reactive node was disposed.
	fn disposed(&self, _record: &DisposalRecord) {}

	/// `subscriber` started depending on `source`.
	fn subscribed(&self, _source: NodeId, _subscriber: NodeId) {}

	/// `subscriber` stopped depending on `source`.
	fn unsubscribed(&self, _source: NodeId, _subscriber: NodeId) {}

	/// A signal or trigger was written / notified.
	fn set(&self, _signal: NodeId, _tx: TxId, _caller: Option<&'static Location<'static>>) {}

	/// A memo or effect began executing.
	fn run_started(&self, _node: NodeId, _tx: TxId) {}

	/// A memo or effect finished executing.
	fn run_finished(&self, _node: NodeId, _tx: TxId, _changed: bool, _duration_ns: u64) {}

	/// A reactive cycle or infinite effect loop was detected.
	fn cycle_detected(&self, _steps: &[CycleStep]) {}

	/// A disposed reactive handle was accessed.
	fn use_after_dispose(&self, _report: &UseAfterDisposeReport) {}
}

/// Installs a process-wide reactive graph [`Observer`], returning any previous
/// one.
pub fn set_observer(observer: Arc<dyn Observer>) -> Option<Arc<dyn Observer>> {
	let previous = OBSERVER.write().replace(observer);
	OBSERVER_ACTIVE.store(true, Ordering::Release);
	previous
}

/// Removes the installed [`Observer`], restoring the zero-overhead fast path.
pub fn clear_observer() -> Option<Arc<dyn Observer>> {
	OBSERVER_ACTIVE.store(false, Ordering::Release);
	OBSERVER.write().take()
}

/// Whether an observer is currently installed.
#[inline]
#[must_use]
pub fn has_observer() -> bool {
	OBSERVER_ACTIVE.load(Ordering::Relaxed)
}

#[inline]
fn with_observer(f: impl FnOnce(&dyn Observer)) {
	if !OBSERVER_ACTIVE.load(Ordering::Acquire) {
		return;
	}

	let observer = OBSERVER.read().clone();

	if let Some(observer) = observer {
		f(observer.as_ref());
	}
}

#[inline]
pub(crate) fn emit_created(
	node: NodeId,
	kind: NodeKind,
	defined_at: Option<&'static Location<'static>>,
	owner: Option<OwnerId>,
) {
	with_observer(|obs| obs.created(node, kind, defined_at, owner));
}

#[inline]
pub(crate) fn emit_disposed(record: &DisposalRecord) {
	with_observer(|obs| obs.disposed(record));
}

#[inline]
pub(crate) fn emit_subscribed(source: NodeId, subscriber: NodeId) {
	with_observer(|obs| obs.subscribed(source, subscriber));
}

#[inline]
pub(crate) fn emit_unsubscribed(source: NodeId, subscriber: NodeId) {
	with_observer(|obs| obs.unsubscribed(source, subscriber));
}

#[inline]
pub(crate) fn emit_set(signal: NodeId, tx: TxId, caller: Option<&'static Location<'static>>) {
	with_observer(|obs| obs.set(signal, tx, caller));
}

#[inline]
pub(crate) fn emit_run_started(node: NodeId, tx: TxId) {
	with_observer(|obs| obs.run_started(node, tx));
}

#[inline]
pub(crate) fn emit_run_finished(node: NodeId, tx: TxId, changed: bool, duration_ns: u64) {
	with_observer(|obs| obs.run_finished(node, tx, changed, duration_ns));
}

#[inline]
pub(crate) fn emit_cycle_detected(steps: &[CycleStep]) {
	with_observer(|obs| obs.cycle_detected(steps));
}

#[inline]
pub(crate) fn emit_use_after_dispose(report: &UseAfterDisposeReport) {
	with_observer(|obs| obs.use_after_dispose(report));
}

/// Live metadata for one node in a [`GraphSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GraphNode {
	/// Node id.
	pub id: NodeId,
	/// Node kind.
	pub kind: NodeKind,
	/// Creation source site.
	pub defined_at: Option<SourceSite>,
	/// Owning scope, if arena-owned.
	pub owner: Option<OwnerId>,
	/// Optional human/agent-readable label.
	pub label: Option<String>,
	/// Upstream sources this node currently reads.
	pub sources: BTreeSet<NodeId>,
	/// Downstream subscribers currently reading this node.
	pub subscribers: BTreeSet<NodeId>,
	/// Number of times this node has been written or executed.
	pub runs: u64,
	/// Last transaction that touched this node.
	pub last_tx: TxId,
	/// Duration of the last execution in nanoseconds.
	pub last_duration_ns: u64,
}

/// One causal execution record captured by [`GraphRecorder`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ExecutionEntry {
	/// Transaction id.
	pub tx: TxId,
	/// Node that wrote or executed.
	pub node: NodeId,
	/// Kind of node, if still known.
	pub kind: Option<NodeKind>,
	/// True if this entry is a root signal write; false if it is a memo/effect
	/// run.
	pub is_write: bool,
	/// Whether a memo/effect produced a changed output.
	pub changed: bool,
	/// Duration in nanoseconds (0 for writes).
	pub duration_ns: u64,
	/// Trigger caller site (for writes) or node definition site.
	pub site: Option<SourceSite>,
}

/// Point-in-time queryable snapshot of the live reactive graph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GraphSnapshot {
	/// All currently live nodes keyed by id.
	pub nodes: BTreeMap<NodeId, GraphNode>,
	/// Recent writes and reactive runs in chronological order.
	pub history: Vec<ExecutionEntry>,
	/// Recent disposal tombstones.
	pub recent_disposals: Vec<DisposalRecord>,
	/// Detected cycles.
	pub cycles: Vec<Vec<CycleStep>>,
	/// Recorded use-after-dispose events.
	pub use_after_disposes: Vec<UseAfterDisposeReport>,
}

impl GraphSnapshot {
	/// Explains why `target` ran in its latest transaction by tracing backward
	/// from `target` through its subscribed upstream sources to the root signal
	/// write(s) in the same transaction.
	#[must_use]
	pub fn why_ran(&self, target: NodeId) -> Vec<ExecutionEntry> {
		let Some(node) = self.nodes.get(&target) else {
			return Vec::new();
		};
		let tx = node.last_tx;

		if tx == TxId::ZERO {
			return Vec::new();
		}

		// Collect all upstream ancestors of `target` in the dependency graph.
		let mut ancestors = BTreeSet::new();
		let mut stack = vec![target];

		while let Some(current) = stack.pop() {
			if ancestors.insert(current)
				&& let Some(info) = self.nodes.get(&current)
			{
				for &source in &info.sources {
					if !ancestors.contains(&source) {
						stack.push(source);
					}
				}
			}
		}

		self.history
			.iter()
			.filter(|entry| entry.tx == tx && ancestors.contains(&entry.node))
			.cloned()
			.collect()
	}
}

#[derive(Default)]
struct RecorderState {
	nodes: BTreeMap<NodeId, GraphNode>,
	history: VecDeque<ExecutionEntry>,
	recent_disposals: VecDeque<DisposalRecord>,
	cycles: Vec<Vec<CycleStep>>,
	use_after_disposes: Vec<UseAfterDisposeReport>,
}

/// Ready-to-use [`Observer`] that mirrors the live reactive graph for
/// `DevTools`, MCP inspection, and tests.
#[derive(Default)]
pub struct GraphRecorder {
	state: RwLock<RecorderState>,
}

impl GraphRecorder {
	/// Creates a new empty graph recorder.
	#[must_use]
	pub fn new() -> Arc<Self> {
		Arc::new(Self::default())
	}

	/// Assigns a human/agent-readable label to a live node.
	pub fn label_node(&self, node: NodeId, label: impl Into<String>) {
		if let Some(entry) = self.state.write().nodes.get_mut(&node) {
			entry.label = Some(label.into());
		}
	}

	/// Takes a consistent snapshot of the current graph state.
	#[must_use]
	pub fn snapshot(&self) -> GraphSnapshot {
		let state = self.state.read();
		GraphSnapshot {
			nodes: state.nodes.clone(),
			history: state.history.iter().cloned().collect(),
			recent_disposals: state.recent_disposals.iter().cloned().collect(),
			cycles: state.cycles.clone(),
			use_after_disposes: state.use_after_disposes.clone(),
		}
	}

	/// Clears execution history and forensic logs while keeping live nodes.
	pub fn clear_history(&self) {
		let mut state = self.state.write();
		state.history.clear();
		state.recent_disposals.clear();
		state.cycles.clear();
		state.use_after_disposes.clear();
	}

	fn push_history(state: &mut RecorderState, entry: ExecutionEntry) {
		if state.history.len() >= MAX_EXECUTION_HISTORY {
			state.history.pop_front();
		}

		state.history.push_back(entry);
	}
}

impl Observer for GraphRecorder {
	fn created(
		&self,
		node: NodeId,
		kind: NodeKind,
		defined_at: Option<&'static Location<'static>>,
		owner: Option<OwnerId>,
	) {
		let mut state = self.state.write();
		state.nodes.insert(
			node,
			GraphNode {
				id: node,
				kind,
				defined_at: defined_at.map(SourceSite::from_location),
				owner,
				label: None,
				sources: BTreeSet::new(),
				subscribers: BTreeSet::new(),
				runs: 0,
				last_tx: TxId::ZERO,
				last_duration_ns: 0,
			},
		);
	}

	fn disposed(&self, record: &DisposalRecord) {
		let mut state = self.state.write();

		if let Some(removed) = state.nodes.remove(&record.node) {
			for source in removed.sources {
				if let Some(source_node) = state.nodes.get_mut(&source) {
					source_node.subscribers.remove(&record.node);
				}
			}

			for sub in removed.subscribers {
				if let Some(sub_node) = state.nodes.get_mut(&sub) {
					sub_node.sources.remove(&record.node);
				}
			}
		}

		if state.recent_disposals.len() >= MAX_EXECUTION_HISTORY {
			state.recent_disposals.pop_front();
		}

		state.recent_disposals.push_back(record.clone());
	}

	fn subscribed(&self, source: NodeId, subscriber: NodeId) {
		let mut state = self.state.write();

		if let Some(src) = state.nodes.get_mut(&source) {
			src.subscribers.insert(subscriber);
		}

		if let Some(sub) = state.nodes.get_mut(&subscriber) {
			sub.sources.insert(source);
		}
	}

	fn unsubscribed(&self, source: NodeId, subscriber: NodeId) {
		let mut state = self.state.write();

		if let Some(src) = state.nodes.get_mut(&source) {
			src.subscribers.remove(&subscriber);
		}

		if let Some(sub) = state.nodes.get_mut(&subscriber) {
			sub.sources.remove(&source);
		}
	}

	fn set(&self, signal: NodeId, tx: TxId, caller: Option<&'static Location<'static>>) {
		let mut state = self.state.write();
		let kind = if let Some(node) = state.nodes.get_mut(&signal) {
			node.runs = node.runs.saturating_add(1);
			node.last_tx = tx;
			Some(node.kind)
		} else {
			None
		};

		Self::push_history(
			&mut state,
			ExecutionEntry {
				tx,
				node: signal,
				kind,
				is_write: true,
				changed: true,
				duration_ns: 0,
				site: caller.map(SourceSite::from_location),
			},
		);
	}

	fn run_finished(&self, node: NodeId, tx: TxId, changed: bool, duration_ns: u64) {
		let mut state = self.state.write();
		let (kind, site) = if let Some(entry) = state.nodes.get_mut(&node) {
			entry.runs = entry.runs.saturating_add(1);
			entry.last_tx = tx;
			entry.last_duration_ns = duration_ns;
			(Some(entry.kind), entry.defined_at.clone())
		} else {
			(None, None)
		};

		Self::push_history(
			&mut state,
			ExecutionEntry {
				tx,
				node,
				kind,
				is_write: false,
				changed,
				duration_ns,
				site,
			},
		);
	}

	fn cycle_detected(&self, steps: &[CycleStep]) {
		self.state.write().cycles.push(steps.to_vec());
	}

	fn use_after_dispose(&self, report: &UseAfterDisposeReport) {
		self.state.write().use_after_disposes.push(report.clone());
	}
}
