//! Live causal reactive graph and zero-PII flight recorder instrumentation for
//! `DevTools` and MCP agents.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit_devtools_protocol::FlightEventSnapshot;
use leptoskit_devtools_protocol::ReactiveCycleStepSnapshot;
use leptoskit_devtools_protocol::ReactiveDisposalSnapshot;
use leptoskit_devtools_protocol::ReactiveEdgeSnapshot;
use leptoskit_devtools_protocol::ReactiveExecutionSnapshot;
use leptoskit_devtools_protocol::ReactiveGraphSnapshot;
use leptoskit_devtools_protocol::ReactiveNodeSnapshot;
use leptoskit_devtools_protocol::ReactiveUseAfterDisposeSnapshot;
use leptoskit_devtools_protocol::SourceLocation;
use leptoskit_reactive::GraphRecorder;
use leptoskit_reactive::SourceSite;
use leptoskit_reactive::TxId;
use leptoskit_reactive::observer::DisposalRecord;
use leptoskit_reactive::observer::GraphSnapshot;

static RECORDER: OnceLock<Arc<GraphRecorder>> = OnceLock::new();

/// Ensures the process-wide [`GraphRecorder`] is installed as the active
/// `leptoskit_reactive` observer and returns a handle to it.
pub fn install_reactive_observer() -> Arc<GraphRecorder> {
	let recorder = Arc::clone(RECORDER.get_or_init(GraphRecorder::new));
	let _ = leptoskit_reactive::observer::set_observer(
		Arc::clone(&recorder) as Arc<dyn leptoskit_reactive::Observer>
	);
	recorder
}

/// Captures a point-in-time [`ReactiveGraphSnapshot`] if the `DevTools`
/// reactive observer has been installed (or always includes the thread's
/// zero-PII flight recorder breadcrumbs when available).
#[must_use]
pub fn current_snapshot() -> Option<ReactiveGraphSnapshot> {
	let recorder = RECORDER.get()?;
	Some(from_graph_snapshot(&recorder.snapshot()))
}

/// Captures a [`ReactiveGraphSnapshot`] from an explicit [`GraphRecorder`] and
/// the current thread's zero-PII flight recorder ring buffer.
#[must_use]
pub fn snapshot_from(recorder: &GraphRecorder) -> ReactiveGraphSnapshot {
	from_graph_snapshot(&recorder.snapshot())
}

fn to_location(site: &SourceSite) -> SourceLocation {
	SourceLocation {
		file: site.file.clone().into_owned(),
		line: site.line,
		column: site.column,
	}
}

fn kind_name(kind: leptoskit_reactive::NodeKind) -> String {
	match kind {
		leptoskit_reactive::NodeKind::Signal => "signal",
		leptoskit_reactive::NodeKind::Memo => "memo",
		leptoskit_reactive::NodeKind::Effect => "effect",
		leptoskit_reactive::NodeKind::ImmediateEffect => "immediate_effect",
		leptoskit_reactive::NodeKind::RenderEffect => "render_effect",
		leptoskit_reactive::NodeKind::Trigger => "trigger",
		leptoskit_reactive::NodeKind::Owner => "owner",
		leptoskit_reactive::NodeKind::StoredValue => "stored_value",
		leptoskit_reactive::NodeKind::Store => "store",
		leptoskit_reactive::NodeKind::CustomSubscriber => "custom_subscriber",
	}
	.to_owned()
}

fn to_disposal(record: &DisposalRecord) -> ReactiveDisposalSnapshot {
	ReactiveDisposalSnapshot {
		node: record.node.0,
		kind: kind_name(record.kind),
		created_at: record.created_at.as_ref().map(to_location),
		owner: record.owner.map(|id| id.0),
		owner_defined_at: record.owner_defined_at.as_ref().map(to_location),
		disposed_tx: record.disposed_tx.0,
		disposed_at: record.disposed_at.as_ref().map(to_location),
	}
}

fn from_graph_snapshot(snapshot: &GraphSnapshot) -> ReactiveGraphSnapshot {
	let mut nodes = Vec::with_capacity(snapshot.nodes.len());
	let mut edges = Vec::new();

	for node in snapshot.nodes.values() {
		nodes.push(ReactiveNodeSnapshot {
			id: node.id.0,
			kind: kind_name(node.kind),
			defined_at: node.defined_at.as_ref().map(to_location),
			owner: node.owner.map(|id| id.0),
			alive: true,
			run_count: node.runs,
			last_run_tx: (node.last_tx != TxId::ZERO).then_some(node.last_tx.0),
			last_duration_ns: (node.runs > 0).then_some(node.last_duration_ns),
		});

		for &subscriber in &node.subscribers {
			edges.push(ReactiveEdgeSnapshot {
				source: node.id.0,
				subscriber: subscriber.0,
			});
		}
	}

	// Map each transaction id to its root signal write (id + caller site) so
	// downstream memo/effect runs carry direct causal provenance.
	let mut root_writes: BTreeMap<TxId, (u64, Option<SourceLocation>)> = BTreeMap::new();

	for entry in &snapshot.history {
		if entry.is_write {
			root_writes
				.entry(entry.tx)
				.or_insert_with(|| (entry.node.0, entry.site.as_ref().map(to_location)));
		}
	}

	let recent_executions = snapshot
		.history
		.iter()
		.filter(|entry| !entry.is_write)
		.map(|entry| {
			let (trigger, trigger_location) = root_writes
				.get(&entry.tx)
				.map_or((None, None), |(id, loc)| (Some(*id), loc.clone()));
			ReactiveExecutionSnapshot {
				node: entry.node.0,
				tx: entry.tx.0,
				trigger,
				trigger_location,
				changed: entry.changed,
				duration_ns: entry.duration_ns,
			}
		})
		.collect();

	let cycles = snapshot
		.cycles
		.iter()
		.map(|cycle| {
			cycle
				.iter()
				.map(|step| ReactiveCycleStepSnapshot {
					node: step.node.0,
					kind: kind_name(step.kind),
					defined_at: step.defined_at.as_ref().map(to_location),
				})
				.collect()
		})
		.collect();

	let disposals = snapshot.recent_disposals.iter().map(to_disposal).collect();

	let use_after_disposes = snapshot
		.use_after_disposes
		.iter()
		.map(|report| ReactiveUseAfterDisposeSnapshot {
			node: report.node.0,
			kind: kind_name(report.kind),
			operation: report.operation.clone(),
			access_at: to_location(&report.access_at),
			active_subscriber: report.active_subscriber.map(|id| id.0),
			disposal: report.disposal.as_ref().map(to_disposal),
		})
		.collect();

	let flight_events = leptoskit_reactive::flight_recorder::snapshot()
		.into_iter()
		.map(|event| FlightEventSnapshot {
			seq: event.seq,
			tx: event.tx.0,
			kind: event.kind.as_str().to_owned(),
			node: event.node.map(|id| id.0),
			site_id: event.site_id.map(|id| id.0),
			location: event.location.as_ref().map(to_location),
			tag: event.tag,
		})
		.collect();

	ReactiveGraphSnapshot {
		nodes,
		edges,
		recent_executions,
		cycles,
		disposals,
		use_after_disposes,
		flight_events,
	}
}
