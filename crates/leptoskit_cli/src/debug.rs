//! `leptoskit debug`: the running tree, its errors, its commits, and offline
//! trace inspection and replay.
//!
//! Live commands talk to the hub started by `leptoskit dev` (the same text the
//! devtools MCP tools return). Trace commands (`traces`, `trace show`,
//! `replay`) read `.leptoskit/traces/` and replay native Wasm guests headlessly.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;
use leptoskit_trace::CaptureReason;
use leptoskit_trace::Header;
use leptoskit_trace::Input;
use leptoskit_trace::Observation;
use leptoskit_trace::Outcome;
use leptoskit_trace::Redaction;
use leptoskit_trace::ReplayOutcome;
use leptoskit_trace::TapeEntry;
use leptoskit_trace::Trace;
use leptoskit_trace::TreeNode;
use leptoskit_trace::TreeSnapshot;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::replay::ReplayOptions;
use leptoskit_wasm::replay::replay_with_options;
use leptoskit_wasm::replay::replay_with_snapshots;
use serde::Serialize;

use crate::mcp::devtools::Report;
use crate::mcp::devtools::report;
use crate::trace_store::TraceStore;
use crate::trace_store::TraceSummary;

/// What to print. Absent means the element tree.
#[derive(Debug, Subcommand)]
pub enum DebugCommand {
	/// Prints the element tree: kind, text, classes, frame, and source line.
	Tree {
		/// A session id, a platform, or the app name.
		#[arg(long)]
		session: Option<String>,
		/// How many levels to print.
		#[arg(long)]
		depth: Option<u64>,
	},
	/// Prints failed plugin calls and server attempts.
	Errors {
		/// A session id, a platform, or the app name.
		#[arg(long)]
		session: Option<String>,
	},
	/// Prints render commits and, when the app was profiling, layout and draw
	/// time.
	Performance {
		/// A session id, a platform, or the app name.
		#[arg(long)]
		session: Option<String>,
	},
	/// Prints the hub address. Open it to use the inspector.
	Open,
	/// Lists recorded traces in `.leptoskit/traces/`.
	Traces {
		/// Print JSON instead of human-readable text.
		#[arg(long)]
		json: bool,
	},
	/// Inspects a recorded trace file.
	Trace {
		#[command(subcommand)]
		command: TraceCommand,
	},
	/// Replays a recorded trace headlessly against its guest Wasm binary.
	Replay {
		/// Trace id (in `.leptoskit/traces/`) or path to a `.lktrace` file.
		trace: String,
		/// Stop before executing this tape step and print the element tree.
		#[arg(long)]
		until: Option<u64>,
		/// Path to the guest `.wasm` module if not cached in
		/// `.leptoskit/traces/guests/`.
		#[arg(long)]
		guest: Option<PathBuf>,
		/// Maximum tree depth printed with `--until`.
		#[arg(long)]
		depth: Option<usize>,
		/// Print JSON instead of human-readable text.
		#[arg(long)]
		json: bool,
	},
}

/// Subcommands under `leptoskit debug trace`.
#[derive(Debug, Subcommand)]
pub enum TraceCommand {
	/// Shows a trace's outcome, header metadata, recent inputs, and
	/// observation counts.
	Show {
		/// Trace id (in `.leptoskit/traces/`) or path to a `.lktrace` file.
		trace: String,
		/// Print JSON instead of human-readable text.
		#[arg(long)]
		json: bool,
		/// Maximum number of trailing inputs to show.
		#[arg(long, default_value_t = 20)]
		inputs: usize,
	},
}

/// JSON-serializable report for `lk debug traces`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TracesReport {
	pub total: usize,
	pub shown: usize,
	pub truncated: bool,
	pub traces: Vec<TraceSummary>,
}

/// Observation category counts in a trace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ObservationCounts {
	pub total: usize,
	pub commits: usize,
	pub plugin_requests: usize,
	pub logs: usize,
	pub breadcrumbs: usize,
}

/// Resolved target widget for an [`Input::Event`], when a replay snapshot is
/// available.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct EventTarget {
	pub wire_id: i64,
	pub resolved: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub kind: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub text: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub label: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub component: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub source: Option<String>,
}

/// One tape entry described in plain words.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct DescribedInput {
	pub seq: u64,
	pub offset_ms: u64,
	pub kind: String,
	pub description: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub target: Option<EventTarget>,
}

/// JSON-serializable report for `lk debug trace show`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TraceShowReport {
	pub id: String,
	pub path: PathBuf,
	pub header: Header,
	pub truncated: bool,
	pub outcome: Outcome,
	pub observations: ObservationCounts,
	pub total_inputs: usize,
	pub shown_inputs: usize,
	pub inputs_truncated: bool,
	pub inputs: Vec<DescribedInput>,
}

/// JSON-serializable report for `lk debug replay`.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TraceReplayReport {
	pub trace_id: String,
	pub guest_sha256: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub until_step: Option<u64>,
	pub outcome: ReplayOutcome,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub last_step: Option<u64>,
	pub commits: u32,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub tree: Option<TreeSnapshot>,
}

/// Prints one report from the hub or trace store in the working directory.
pub fn run(command: Option<DebugCommand>) -> Result<()> {
	let start = std::env::current_dir()?;
	emit(&report_at(&start, command)?);
	Ok(())
}

/// The report `command` would print, reading the hub or `.leptoskit/traces/`
/// from `start`.
pub fn report_at(start: &Path, command: Option<DebugCommand>) -> Result<String> {
	match command {
		None => report(
			start,
			Report::Tree {
				session: None,
				depth: None,
			},
		)
		.map_err(anyhow::Error::msg),
		Some(DebugCommand::Tree { session, depth }) => {
			report(start, Report::Tree { session, depth }).map_err(anyhow::Error::msg)
		}
		Some(DebugCommand::Errors { session }) => {
			report(start, Report::Errors { session }).map_err(anyhow::Error::msg)
		}
		Some(DebugCommand::Performance { session }) => {
			report(start, Report::Performance { session }).map_err(anyhow::Error::msg)
		}
		Some(DebugCommand::Open) => report(start, Report::Open).map_err(anyhow::Error::msg),
		Some(DebugCommand::Traces { json }) => {
			let report = list_traces_report(start, None)?;
			if json {
				Ok(serde_json::to_string_pretty(&report)?)
			} else {
				Ok(format_traces_text(&report, None))
			}
		}
		Some(DebugCommand::Trace {
			command: TraceCommand::Show {
				trace,
				json,
				inputs,
			},
		}) => {
			let report = show_trace_report(start, &trace, inputs, Some(160))?;
			if json {
				Ok(serde_json::to_string_pretty(&report)?)
			} else {
				Ok(format_trace_show_text(&report, Some(160)))
			}
		}
		Some(DebugCommand::Replay {
			trace,
			until,
			guest,
			depth,
			json,
		}) => {
			let mut report = replay_trace_report(start, &trace, until, guest.as_deref())?;
			if json {
				if let Some(max_depth) = depth {
					report.tree = report.tree.map(|tree| prune_tree(&tree, max_depth));
				}

				Ok(serde_json::to_string_pretty(&report)?)
			} else {
				Ok(format_trace_replay_text(
					&report,
					depth,
					Some(160),
					None,
					until.is_some(),
				))
			}
		}
	}
}

pub(crate) fn list_traces_report(start: &Path, limit: Option<usize>) -> Result<TracesReport> {
	let store = TraceStore::open(start);
	let all = store.list()?;
	let total = all.len();

	let traces: Vec<TraceSummary> = match limit {
		Some(cap) => all.into_iter().take(cap).collect(),
		None => all,
	};

	let shown = traces.len();
	Ok(TracesReport {
		total,
		shown,
		truncated: shown < total,
		traces,
	})
}

pub(crate) fn show_trace_report(
	start: &Path,
	trace_ref: &str,
	max_inputs: usize,
	max_text: Option<usize>,
) -> Result<TraceShowReport> {
	let store = TraceStore::open(start);
	let loaded = store.load(trace_ref)?;
	let trace = loaded.trace;
	let total_inputs = trace.tape.len();
	let tail_start = total_inputs.saturating_sub(max_inputs);
	let tail = &trace.tape[tail_start..];
	let snapshots = collect_event_snapshots(&store, &trace, tail);
	let plugin_names = plugin_names_by_id(&trace);

	let inputs = tail
		.iter()
		.map(|entry| describe_input(entry, snapshots.get(&entry.seq), &plugin_names, max_text))
		.collect();

	let observations = count_observations(&trace);

	Ok(TraceShowReport {
		id: loaded.id,
		path: loaded.path,
		header: trace.header,
		truncated: trace.truncated,
		outcome: trace.outcome,
		observations,
		total_inputs,
		shown_inputs: tail.len(),
		inputs_truncated: tail_start > 0,
		inputs,
	})
}

pub(crate) fn replay_trace_report(
	start: &Path,
	trace_ref: &str,
	until: Option<u64>,
	guest: Option<&Path>,
) -> Result<TraceReplayReport> {
	let store = TraceStore::open(start);
	let loaded = store.load(trace_ref)?;
	let guest_bytes = store.find_guest(&loaded.trace.header.guest_sha256, guest)?;

	let report = replay_with_options(
		&loaded.trace,
		&guest_bytes,
		ReplayOptions { until_step: until },
	)?;

	let tree = until.map(|_| report.tree);

	let last_step = match &report.outcome {
		ReplayOutcome::Reproduced { step, .. } => Some(*step),
		ReplayOutcome::Diverged { step, .. } => {
			Some(report.last_step.map_or(*step, |s| s.max(*step)))
		}
		ReplayOutcome::NotReproduced => report.last_step,
	};

	Ok(TraceReplayReport {
		trace_id: loaded.id,
		guest_sha256: loaded.trace.header.guest_sha256,
		until_step: until,
		outcome: report.outcome,
		last_step,
		commits: report.commits,
		tree,
	})
}

fn collect_event_snapshots(
	store: &TraceStore,
	trace: &Trace,
	entries: &[TapeEntry],
) -> BTreeMap<u64, TreeSnapshot> {
	let event_steps: Vec<u64> = entries
		.iter()
		.filter(|entry| matches!(entry.input, Input::Event { .. }))
		.map(|entry| entry.seq)
		.collect();

	if event_steps.is_empty()
		|| trace.truncated
		|| trace.header.abi_version != leptoskit_wasm::ABI_VERSION
	{
		return BTreeMap::new();
	}

	let Ok(guest_bytes) = store.find_guest(&trace.header.guest_sha256, None) else {
		return BTreeMap::new();
	};

	replay_with_snapshots(trace, &guest_bytes, &event_steps)
		.map(|(_, snapshots)| snapshots)
		.unwrap_or_default()
}

fn plugin_names_by_id(trace: &Trace) -> HashMap<u32, String> {
	let mut names = HashMap::new();

	for entry in &trace.observations {
		if let Observation::PluginRequest {
			plugin,
			plugin_name: Some(name),
			..
		} = &entry.observation
		{
			names.entry(*plugin).or_insert_with(|| name.clone());
		}
	}

	names
}

fn count_observations(trace: &Trace) -> ObservationCounts {
	let mut counts = ObservationCounts {
		total: trace.observations.len(),
		..ObservationCounts::default()
	};

	for entry in &trace.observations {
		match entry.observation {
			Observation::Commit { .. } => counts.commits += 1,
			Observation::PluginRequest { .. } => counts.plugin_requests += 1,
			Observation::Log { .. } => counts.logs += 1,
			Observation::Breadcrumb { .. } => counts.breadcrumbs += 1,
		}
	}

	counts
}

fn describe_input(
	entry: &TapeEntry,
	snapshot: Option<&TreeSnapshot>,
	plugin_names: &HashMap<u32, String>,
	max_text: Option<usize>,
) -> DescribedInput {
	let mut target = None;

	let description = match &entry.input {
		Input::WireFeatures { features } => format!("offered wire features 0x{features:x}"),
		Input::Start => "started guest (leptoskit_main)".to_owned(),
		Input::Viewport { width, height } => format!("set viewport to {width}x{height}"),
		Input::DarkMode { dark } => {
			if *dark {
				"set dark mode on".to_owned()
			} else {
				"set dark mode off".to_owned()
			}
		}
		Input::TextScale { factor } => format!("set text size to {:.0}%", factor * 100.0),
		Input::Clock { unix_ms } => format!("read wall clock ({unix_ms} ms)"),
		Input::Event {
			wire_id,
			event_kind,
			payload,
		} => {
			let kind_name = EventKind::from_code(*event_kind).map_or_else(
				|| format!("event({event_kind})"),
				|kind| kind.name().to_owned(),
			);
			let node = snapshot.and_then(|snap| find_node_by_wire_id(snap, *wire_id));
			let resolved_target = build_event_target(*wire_id, node);
			let target_desc = format_event_target(&resolved_target, max_text);
			target = Some(resolved_target);

			if let Some(bytes) = payload.as_deref().filter(|bytes| !bytes.is_empty()) {
				let payload_desc = format_bytes_preview(bytes, max_text.unwrap_or(120));
				format!("{kind_name} on {target_desc} ({payload_desc})")
			} else {
				format!("{kind_name} on {target_desc}")
			}
		}
		Input::SystemBack => "system back".to_owned(),
		Input::WakePlugins => "woke plugins".to_owned(),
		Input::ReplaceGuest {
			guest_sha256,
			wire_features,
		} => format!(
			"replaced guest {} (features 0x{wire_features:x})",
			short_hex(guest_sha256)
		),
		Input::PluginVersion { version } => format!("queried plugin bridge version -> {version}"),
		Input::PluginResolve { name, result } => format!("resolved plugin \"{name}\" -> {result}"),
		Input::PluginSubmit {
			plugin,
			method,
			result,
		} => {
			if let Some(name) = plugin_names.get(plugin) {
				format!("submitted `{name}` (plugin #{plugin}, method {method}) -> {result}")
			} else {
				format!("submitted plugin #{plugin} method {method} -> {result}")
			}
		}
		Input::PluginResultLen { call_id, result } => {
			format!("checked plugin call #{call_id} result length -> {result}")
		}
		Input::PluginTakeResult {
			call_id,
			result,
			bytes,
		} => {
			if bytes.is_empty() {
				format!("took plugin call #{call_id} result -> {result}")
			} else {
				let preview = format_bytes_preview(bytes, max_text.unwrap_or(120));
				format!(
					"took plugin call #{call_id} result -> {result} ({} bytes: {preview})",
					bytes.len()
				)
			}
		}
		Input::PluginCancel { call_id, result } => {
			format!("cancelled plugin call #{call_id} -> {result}")
		}
		Input::PluginEventInfo { result, info } => {
			if info.is_some() {
				format!("polled plugin event info -> {result} (event ready)")
			} else {
				format!("polled plugin event info -> {result}")
			}
		}
		Input::PluginTakeEvent { result, bytes } => {
			if bytes.is_empty() {
				format!("took plugin event -> {result}")
			} else {
				let preview = format_bytes_preview(bytes, max_text.unwrap_or(120));
				format!(
					"took plugin event -> {result} ({} bytes: {preview})",
					bytes.len()
				)
			}
		}
	};

	DescribedInput {
		seq: entry.seq,
		offset_ms: entry.offset_ms,
		kind: entry.input.kind_name().to_owned(),
		description,
		target,
	}
}

fn find_node_by_wire_id(snapshot: &TreeSnapshot, wire_id: i64) -> Option<&TreeNode> {
	let root = snapshot.root.as_ref()?;
	let mut stack = vec![root];

	while let Some(node) = stack.pop() {
		if node.wire_id == Some(wire_id) {
			return Some(node);
		}

		for child in node.children.iter().rev() {
			stack.push(child);
		}
	}

	None
}

fn build_event_target(wire_id: i64, node: Option<&TreeNode>) -> EventTarget {
	match node {
		Some(node) => EventTarget {
			wire_id,
			resolved: true,
			kind: Some(node.kind.clone()),
			text: node.text.clone(),
			label: node.label.clone(),
			component: node.component.clone(),
			source: node.source.clone(),
		},
		None => EventTarget {
			wire_id,
			resolved: false,
			kind: None,
			text: None,
			label: None,
			component: None,
			source: None,
		},
	}
}

fn format_event_target(target: &EventTarget, max_text: Option<usize>) -> String {
	if !target.resolved {
		return format!("wire node #{}", target.wire_id);
	}

	let mut out = target.kind.clone().unwrap_or_else(|| "Unknown".to_owned());

	if let Some(text) = &target.text {
		let _ = write!(out, " {:?}", truncate_text(text, max_text.unwrap_or(80)));
	} else if let Some(label) = &target.label {
		let _ = write!(
			out,
			" label={:?}",
			truncate_text(label, max_text.unwrap_or(80))
		);
	}

	if let Some(label) = &target.label
		&& target.text.as_deref() != Some(label.as_str())
		&& target.text.is_some()
	{
		let _ = write!(
			out,
			" label={:?}",
			truncate_text(label, max_text.unwrap_or(80))
		);
	}

	match (&target.component, &target.source) {
		(Some(comp), Some(src)) => {
			let _ = write!(out, " (<{comp}> at {src})");
		}
		(Some(comp), None) => {
			let _ = write!(out, " (<{comp}>)");
		}
		(None, Some(src)) => {
			let _ = write!(out, " ({src})");
		}
		(None, None) => {}
	}

	out
}

pub(crate) fn format_traces_text(report: &TracesReport, max_text: Option<usize>) -> String {
	if report.traces.is_empty() {
		return "No traces found in .leptoskit/traces/.".to_owned();
	}

	let mut out = String::new();

	for summary in &report.traces {
		let app = summary.header.app_name.as_deref().unwrap_or("unknown");
		let platform = summary.header.platform.as_deref().unwrap_or("unknown");
		let outcome = format_outcome_short(&summary.outcome, max_text.unwrap_or(120));
		let guest_status = if summary.has_guest {
			"guest cached"
		} else {
			"no cached guest"
		};

		let _ = writeln!(
			out,
			"{}  {app} ({platform})  {outcome}  [{} inputs, {guest_status}]",
			summary.id, summary.tape_len
		);
	}

	if report.truncated {
		let _ = writeln!(
			out,
			"… showing {} of {} traces (pass a larger limit for more)",
			report.shown, report.total
		);
	}

	out.trim_end().to_owned()
}

pub(crate) fn format_trace_show_text(report: &TraceShowReport, max_text: Option<usize>) -> String {
	let mut out = String::new();
	let max_len = max_text.unwrap_or(240);

	let _ = writeln!(out, "Trace: {}", report.id);
	let _ = writeln!(
		out,
		"Outcome: {}",
		format_outcome_full(&report.outcome, max_len)
	);
	let _ = writeln!(out, "Header:");
	let _ = writeln!(
		out,
		"  app: {}",
		report.header.app_name.as_deref().unwrap_or("(none)")
	);
	let _ = writeln!(
		out,
		"  version: {} (leptoskit {})",
		report.header.app_version.as_deref().unwrap_or("(none)"),
		report.header.leptoskit_version
	);
	let _ = writeln!(
		out,
		"  platform: {}",
		report.header.platform.as_deref().unwrap_or("(none)")
	);
	let _ = writeln!(out, "  guest digest: {}", report.header.guest_sha256);
	let _ = writeln!(
		out,
		"  source revision: {}",
		report.header.source_revision.as_deref().unwrap_or("(none)")
	);

	let _ = writeln!(
		out,
		"  ABI: v{} (wire_features=0x{:x}, fuel_budget={}, capture={}, format=v{})",
		report.header.abi_version,
		report.header.wire_features,
		report.header.fuel_budget,
		format_capture_reason(report.header.capture_reason),
		report.header.format_version,
	);
	let _ = writeln!(
		out,
		"  redaction: {}",
		format_redaction(report.header.redaction)
	);
	let _ = writeln!(out, "  truncated: {}", report.truncated);

	let _ = writeln!(
		out,
		"Observations: {} total ({} commits, {} plugin requests, {} logs, {} breadcrumbs)",
		report.observations.total,
		report.observations.commits,
		report.observations.plugin_requests,
		report.observations.logs,
		report.observations.breadcrumbs,
	);

	if report.inputs.is_empty() {
		let _ = writeln!(out, "Inputs: 0 of {} shown", report.total_inputs);
	} else {
		let header = if report.inputs_truncated {
			format!(
				"Last {} of {} inputs:",
				report.shown_inputs, report.total_inputs
			)
		} else {
			format!("Inputs ({}):", report.total_inputs)
		};

		let _ = writeln!(out, "{header}");

		for input in &report.inputs {
			let _ = writeln!(
				out,
				"  #{} (+{}ms) {}",
				input.seq, input.offset_ms, input.description
			);
		}
	}

	out.trim_end().to_owned()
}

pub(crate) fn format_trace_replay_text(
	report: &TraceReplayReport,
	depth: Option<usize>,
	max_text: Option<usize>,
	max_nodes: Option<usize>,
	show_tree: bool,
) -> String {
	let mut out = String::new();
	let max_len = max_text.unwrap_or(240);

	match &report.outcome {
		ReplayOutcome::Reproduced { step, outcome } => {
			let _ = writeln!(
				out,
				"Reproduced at step {step}: {}",
				format_outcome_full(outcome, max_len)
			);
		}
		ReplayOutcome::Diverged {
			step,
			expected,
			found,
		} => {
			let _ = writeln!(out, "Diverged at step {step}");
			let _ = writeln!(out, "  expected: {}", truncate_text(expected, max_len));
			let _ = writeln!(out, "  found: {}", truncate_text(found, max_len));
		}
		ReplayOutcome::NotReproduced => {
			if let Some(until) = report.until_step {
				let _ = writeln!(out, "NotReproduced (stopped before step {until})");
			} else {
				let _ = writeln!(out, "NotReproduced (tape finished cleanly)");
			}
		}
	}

	let last_step = report
		.last_step
		.map_or_else(|| "none".to_owned(), |step| step.to_string());
	let _ = writeln!(
		out,
		"Trace: {} (commits: {}, last_step: {last_step})",
		report.trace_id, report.commits
	);

	if show_tree && let Some(tree) = &report.tree {
		let _ = writeln!(out, "Tree:");
		format_tree_snapshot(tree, depth, max_text.unwrap_or(80), max_nodes, &mut out);
	}

	out.trim_end().to_owned()
}

fn format_tree_snapshot(
	tree: &TreeSnapshot,
	depth: Option<usize>,
	max_text: usize,
	max_nodes: Option<usize>,
	out: &mut String,
) {
	let Some(root) = &tree.root else {
		let _ = writeln!(out, "  (empty tree — nothing committed yet)");

		return;
	};

	let max_depth = depth.unwrap_or(usize::MAX);
	let mut printed = 0;
	print_tree_node(root, 0, max_depth, max_text, max_nodes, &mut printed, out);

	if let Some(limit) = max_nodes
		&& printed >= limit
	{
		let _ = writeln!(out, "  … stopped after {limit} nodes; pass a smaller depth");
	}
}

fn print_tree_node(
	node: &TreeNode,
	level: usize,
	max_depth: usize,
	max_text: usize,
	max_nodes: Option<usize>,
	printed: &mut usize,
	out: &mut String,
) {
	if max_nodes.is_some_and(|limit| *printed >= limit) {
		return;
	}
	*printed += 1;

	let indent = "  ".repeat(level + 1);
	let _ = write!(out, "{indent}{} {}", node.id, node.kind);

	if let Some(text) = &node.text {
		let _ = write!(out, " {:?}", truncate_text(text, max_text));
	}

	if let Some(label) = &node.label
		&& node.text.as_deref() != Some(label.as_str())
	{
		let _ = write!(out, " label={:?}", truncate_text(label, max_text));
	}

	if let Some(component) = &node.component {
		let _ = write!(out, " <{component}>");
	}

	for class in &node.classes {
		let _ = write!(out, " .{class}");
	}

	if let Some(frame) = &node.frame {
		let _ = write!(
			out,
			" [{},{} {}x{}]",
			frame.x.round(),
			frame.y.round(),
			frame.width.round(),
			frame.height.round()
		);
	}

	if let Some(source) = &node.source {
		let _ = write!(out, " {source}");
	}

	let _ = writeln!(out);

	if node.children.is_empty() {
		return;
	}

	if level >= max_depth {
		let _ = writeln!(out, "{indent}  … {} more below", count_descendants(node));

		return;
	}

	for child in &node.children {
		print_tree_node(
			child,
			level + 1,
			max_depth,
			max_text,
			max_nodes,
			printed,
			out,
		);
	}
}

fn count_descendants(node: &TreeNode) -> usize {
	node.children
		.iter()
		.map(|child| 1 + count_descendants(child))
		.sum()
}

fn prune_tree(snapshot: &TreeSnapshot, max_depth: usize) -> TreeSnapshot {
	TreeSnapshot {
		root: snapshot
			.root
			.as_ref()
			.map(|root| prune_node(root, 0, max_depth)),
	}
}

fn prune_node(node: &TreeNode, level: usize, max_depth: usize) -> TreeNode {
	let children = if level >= max_depth {
		Vec::new()
	} else {
		node.children
			.iter()
			.map(|child| prune_node(child, level + 1, max_depth))
			.collect()
	};

	TreeNode {
		id: node.id,
		wire_id: node.wire_id,
		kind: node.kind.clone(),
		classes: node.classes.clone(),
		text: node.text.clone(),
		label: node.label.clone(),
		source: node.source.clone(),
		component: node.component.clone(),
		frame: node.frame,
		children,
	}
}

fn format_outcome_short(outcome: &Outcome, max_text: usize) -> String {
	match outcome {
		Outcome::Trap {
			step,
			message,
			panic,
		} => {
			if let Some(panic) = panic {
				let msg = truncate_text(&panic.message, max_text);

				match &panic.location {
					Some(loc) => format!("trap at step {step}: {msg} ({loc})"),
					None => format!("trap at step {step}: {msg}"),
				}
			} else {
				format!("trap at step {step}: {}", truncate_text(message, max_text))
			}
		}
		Outcome::OutOfFuel { step } => format!("out_of_fuel at step {step}"),
		Outcome::ResourceLimit { step } => format!("resource_limit at step {step}"),
		Outcome::ProcessDied => "process_died".to_owned(),
		Outcome::ErrorBoundary { step, message } => {
			format!(
				"error_boundary at step {step}: {}",
				truncate_text(message, max_text)
			)
		}
		Outcome::Captured { note: Some(note) } => {
			format!("captured ({})", truncate_text(note, max_text))
		}
		Outcome::Captured { note: None } => "captured".to_owned(),
	}
}

fn format_outcome_full(outcome: &Outcome, max_text: usize) -> String {
	match outcome {
		Outcome::Trap {
			step,
			message,
			panic,
		} => {
			if let Some(panic) = panic {
				let panic_msg = truncate_text(&panic.message, max_text);
				let trap_msg = truncate_text(message, max_text);

				match &panic.location {
					Some(loc) => {
						format!("Trap at step {step}: {panic_msg} at {loc} (trap: {trap_msg})")
					}
					None => format!("Trap at step {step}: {panic_msg} (trap: {trap_msg})"),
				}
			} else {
				format!("Trap at step {step}: {}", truncate_text(message, max_text))
			}
		}
		Outcome::OutOfFuel { step } => format!("OutOfFuel at step {step}"),
		Outcome::ResourceLimit { step } => format!("ResourceLimit at step {step}"),
		Outcome::ProcessDied => "ProcessDied".to_owned(),
		Outcome::ErrorBoundary { step, message } => {
			format!(
				"ErrorBoundary at step {step}: {}",
				truncate_text(message, max_text)
			)
		}
		Outcome::Captured { note: Some(note) } => {
			format!("Captured ({})", truncate_text(note, max_text))
		}
		Outcome::Captured { note: None } => "Captured".to_owned(),
	}
}

const fn format_capture_reason(reason: CaptureReason) -> &'static str {
	match reason {
		CaptureReason::Trap => "trap",
		CaptureReason::OutOfFuel => "out_of_fuel",
		CaptureReason::ResourceLimit => "resource_limit",
		CaptureReason::ProcessDied => "process_died",
		CaptureReason::ErrorBoundary => "error_boundary",
		CaptureReason::OnDemand => "on_demand",
	}
}

const fn format_redaction(redaction: Redaction) -> &'static str {
	match redaction {
		Redaction::None => "none",
		Redaction::Text => "text",
	}
}

fn format_bytes_preview(bytes: &[u8], max_chars: usize) -> String {
	match std::str::from_utf8(bytes) {
		Ok(text) => format!("{:?}", truncate_text(text.trim(), max_chars)),
		Err(_) => format!("{} binary bytes", bytes.len()),
	}
}

fn truncate_text(text: &str, max_chars: usize) -> String {
	let mut chars = text.chars();
	let prefix: String = chars.by_ref().take(max_chars).collect();

	if chars.next().is_some() {
		format!("{prefix}…")
	} else {
		prefix
	}
}

fn short_hex(hex: &str) -> &str {
	hex.get(..12).unwrap_or(hex)
}

fn emit(text: &str) {
	println!("{text}");
}

#[cfg(test)]
pub(crate) fn crash_on_press_wasm_for_test(props_json: &[u8], panic_json: &[u8]) -> Vec<u8> {
	fn push_uleb(out: &mut Vec<u8>, mut val: usize) {
		loop {
			let mut byte = (val & 0x7f) as u8;
			val >>= 7;

			if val != 0 {
				byte |= 0x80;
			}

			out.push(byte);

			if val == 0 {
				break;
			}
		}
	}

	fn push_sleb(out: &mut Vec<u8>, mut val: i64) {
		loop {
			let byte = (val & 0x7f) as u8;
			val >>= 7;
			let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);

			out.push(if done { byte } else { byte | 0x80 });

			if done {
				break;
			}
		}
	}

	fn push_str(out: &mut Vec<u8>, s: &str) {
		push_uleb(out, s.len());
		out.extend_from_slice(s.as_bytes());
	}

	fn push_section(out: &mut Vec<u8>, id: u8, body: &[u8]) {
		out.push(id);
		push_uleb(out, body.len());
		out.extend_from_slice(body);
	}

	let mut wasm = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

	// Type section: 6 function signatures.
	let mut types = vec![6];
	// 0: (i64, i32) -> ()
	types.extend_from_slice(&[0x60, 2, 0x7e, 0x7f, 0]);
	// 1: (i64, i32, i32) -> ()
	types.extend_from_slice(&[0x60, 3, 0x7e, 0x7f, 0x7f, 0]);
	// 2: (i64, i64, i32) -> ()
	types.extend_from_slice(&[0x60, 3, 0x7e, 0x7e, 0x7f, 0]);
	// 3: () -> ()
	types.extend_from_slice(&[0x60, 0, 0]);
	// 4: (i64, i32, i32, i32) -> i32
	types.extend_from_slice(&[0x60, 4, 0x7e, 0x7f, 0x7f, 0x7f, 1, 0x7f]);
	// 5: () -> i64
	types.extend_from_slice(&[0x60, 0, 1, 0x7e]);
	push_section(&mut wasm, 1, &types);

	// Import section: 4 host imports from "leptoskit".
	let mut imports = vec![4];
	for (name, ty) in [
		("node_create", 0u8),
		("node_set_props", 1u8),
		("node_insert", 2u8),
		("commit", 3u8),
	] {
		push_str(&mut imports, "leptoskit");
		push_str(&mut imports, name);
		imports.push(0x00); // func import
		imports.push(ty);
	}
	push_section(&mut wasm, 2, &imports);

	// Function section: 3 defined functions (leptoskit_main -> 3, leptoskit_event -> 4, leptoskit_panic_info -> 5).
	push_section(&mut wasm, 3, &[3, 3, 4, 5]);

	// Memory section: 1 memory (min 1 page).
	push_section(&mut wasm, 5, &[1, 0x00, 1]);

	// Export section: memory, leptoskit_main (func 4), leptoskit_event (func 5), leptoskit_panic_info (func 6).
	let mut exports = vec![4];
	push_str(&mut exports, "memory");
	exports.extend_from_slice(&[0x02, 0]);
	push_str(&mut exports, "leptoskit_main");
	exports.extend_from_slice(&[0x00, 4]);
	push_str(&mut exports, "leptoskit_event");
	exports.extend_from_slice(&[0x00, 5]);
	push_str(&mut exports, "leptoskit_panic_info");
	exports.extend_from_slice(&[0x00, 6]);
	push_section(&mut wasm, 7, &exports);

	// Code section: 2 function bodies.
	let mut main_body = vec![0]; // 0 locals
	// node_create(1, 0)
	main_body.extend_from_slice(&[0x42, 1, 0x41, 0, 0x10, 0]);
	// node_create(2, 6) -> Button
	main_body.extend_from_slice(&[0x42, 2, 0x41, 6, 0x10, 0]);
	// node_set_props(1, 0, 2)
	main_body.extend_from_slice(&[0x42, 1, 0x41, 0, 0x41, 2, 0x10, 1]);
	// node_set_props(2, 16, props_json.len())
	main_body.extend_from_slice(&[0x42, 2, 0x41, 16, 0x41]);
	push_sleb(&mut main_body, i64::try_from(props_json.len()).unwrap());
	main_body.extend_from_slice(&[0x10, 1]);
	// node_insert(1, 2, 0)
	main_body.extend_from_slice(&[0x42, 1, 0x42, 2, 0x41, 0, 0x10, 2]);

	// commit()
	main_body.extend_from_slice(&[0x10, 3, 0x0b]);

	let event_body = vec![0, 0x00, 0x0b]; // 0 locals, unreachable, end

	let packed = ((512_u64 << 32) | (panic_json.len() as u64)).cast_signed();
	let mut panic_body = vec![0, 0x42]; // 0 locals, i64.const
	push_sleb(&mut panic_body, packed);
	panic_body.push(0x0b);

	let mut code = vec![3];
	push_uleb(&mut code, main_body.len());
	code.extend_from_slice(&main_body);
	push_uleb(&mut code, event_body.len());
	code.extend_from_slice(&event_body);
	push_uleb(&mut code, panic_body.len());
	code.extend_from_slice(&panic_body);
	push_section(&mut wasm, 10, &code);

	// Data section: "{}" at offset 0, props_json at offset 16, panic_json at offset 512.
	let mut data = vec![3];
	data.extend_from_slice(&[0x00, 0x41, 0, 0x0b, 2, b'{', b'}']);
	data.extend_from_slice(&[0x00, 0x41, 16, 0x0b]);
	push_uleb(&mut data, props_json.len());
	data.extend_from_slice(props_json);
	data.extend_from_slice(&[0x00, 0x41]);
	push_sleb(&mut data, 512);
	data.push(0x0b);

	push_uleb(&mut data, panic_json.len());
	data.extend_from_slice(panic_json);
	push_section(&mut wasm, 11, &data);

	wasm
}

#[cfg(test)]
mod tests {
	use leptoskit_trace::encode;
	use leptoskit_trace::sha256_hex;

	use super::*;

	fn wat_guest_bytes() -> Vec<u8> {
		crash_on_press_wasm_for_test(
			br#"{"text":"Press me","source_location":"src/app.rs:19:5","component":"HomeButton"}"#,
			br#"{"message":"button exploded","file":"src/app.rs","line":19,"column":5}"#,
		)
	}

	fn sample_trace(guest: &[u8]) -> Trace {
		let mut host = leptoskit_wasm::WasmHost::headless(guest).expect("load wat host");
		let mut opts = leptoskit_wasm::RecordOptions::for_guest(guest);
		opts.app_name = Some("demo".to_owned());
		opts.app_version = Some("1.2.3".to_owned());
		opts.platform = Some("macos".to_owned());
		opts.source_revision = Some("abc1234".to_owned());
		host.start_recording(opts);
		host.start(390.0, 844.0).expect("start");

		let _ = host.dispatch_wire(2, EventKind::Press, None);
		host.take_trace().expect("take trace")
	}

	#[test]
	fn a_directory_without_a_hub_is_an_error_and_a_report_can_be_printed() {
		let directory =
			std::env::temp_dir().join(format!("leptoskit-debug-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&directory);
		std::fs::create_dir_all(&directory).unwrap();
		let error = report_at(&directory, None).unwrap_err();
		assert!(error.to_string().contains("no hub is running"));
		let error =
			report_at(&directory, Some(DebugCommand::Errors { session: None })).unwrap_err();

		assert!(error.to_string().contains("no hub is running"));
		let error = report_at(
			&directory,
			Some(DebugCommand::Performance { session: None }),
		)
		.unwrap_err();
		assert!(error.to_string().contains("no hub is running"));
		let error = report_at(&directory, Some(DebugCommand::Open)).unwrap_err();
		assert!(error.to_string().contains("no hub is running"));
		let error = report_at(
			&directory,
			Some(DebugCommand::Tree {
				session: Some("web".to_owned()),
				depth: Some(2),
			}),
		)
		.unwrap_err();
		assert!(error.to_string().contains("no hub is running"));
		let _ = run(None);

		emit("tree");
		let _ = std::fs::remove_dir_all(&directory);
	}

	#[test]
	fn debug_traces_and_show_emit_text_and_json() {
		let dir = tempfile::tempdir().unwrap();
		let guest = wat_guest_bytes();
		let trace = sample_trace(&guest);
		let store = TraceStore::at_root(dir.path());
		let id = store.save_trace(&trace, Some(&guest)).unwrap();

		// 1. `traces` text & JSON
		let text = report_at(dir.path(), Some(DebugCommand::Traces { json: false })).unwrap();
		assert!(text.contains(&id), "{text}");
		assert!(text.contains("demo (macos)"), "{text}");
		assert!(text.contains("src/app.rs:19:5"), "{text}");

		let json_str = report_at(dir.path(), Some(DebugCommand::Traces { json: true })).unwrap();
		let json_val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
		assert_eq!(json_val["total"], 1);
		assert_eq!(json_val["traces"][0]["id"], id);

		// 2. `trace show` text & JSON (resolves Button "Press me" + <HomeButton> + src/app.rs:19:5)
		let show_text = report_at(
			dir.path(),
			Some(DebugCommand::Trace {
				command: TraceCommand::Show {
					trace: id.clone(),
					json: false,
					inputs: 20,
				},
			}),
		)
		.unwrap();
		assert!(show_text.contains("button exploded"), "{show_text}");
		assert!(show_text.contains("src/app.rs:19:5"), "{show_text}");
		assert!(show_text.contains(&sha256_hex(&guest)), "{show_text}");
		assert!(show_text.contains("1 commits"), "{show_text}");
		assert!(
			show_text.contains("press on Button \"Press me\" (<HomeButton> at src/app.rs:19:5)"),
			"{show_text}"
		);

		let show_json = report_at(
			dir.path(),
			Some(DebugCommand::Trace {
				command: TraceCommand::Show {
					trace: id,
					json: true,
					inputs: 2,
				},
			}),
		)
		.unwrap();
		let show_val: serde_json::Value = serde_json::from_str(&show_json).unwrap();
		assert_eq!(show_val["shown_inputs"], 2);
		assert_eq!(show_val["inputs_truncated"], true);
		assert_eq!(show_val["observations"]["commits"], 1);
	}

	#[test]
	fn debug_replay_and_until_emit_text_and_json() {
		let dir = tempfile::tempdir().unwrap();
		let guest = wat_guest_bytes();
		let trace = sample_trace(&guest);
		let store = TraceStore::at_root(dir.path());
		let id = store.save_trace(&trace, Some(&guest)).unwrap();

		// 1. `replay` text & JSON (Reproduced)
		let expected_step = match &trace.outcome {
			Outcome::Trap { step, .. } => *step,
			other => panic!("expected Trap outcome, got {other:?}"),
		};

		let replay_text = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: id.clone(),
				until: None,
				guest: None,
				depth: None,
				json: false,
			}),
		)
		.unwrap();
		assert!(
			replay_text.contains(&format!("Reproduced at step {expected_step}")),
			"{replay_text}"
		);
		assert!(
			replay_text.contains(&format!("last_step: {expected_step})")),
			"{replay_text}"
		);
		assert!(replay_text.contains("src/app.rs:19:5"), "{replay_text}");

		let replay_json = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: id.clone(),
				until: None,
				guest: None,
				depth: None,
				json: true,
			}),
		)
		.unwrap();
		let replay_val: serde_json::Value = serde_json::from_str(&replay_json).unwrap();
		assert_eq!(replay_val["outcome"]["status"], "reproduced");
		assert_eq!(replay_val["outcome"]["detail"]["step"], expected_step);
		assert_eq!(replay_val["last_step"], expected_step);
		assert!(replay_val.get("tree").is_none());

		// 2. `replay --until` with `--depth` text & JSON
		let event_seq = trace
			.tape
			.iter()
			.find(|entry| matches!(entry.input, Input::Event { .. }))
			.unwrap()
			.seq;
		let until_text = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: id.clone(),
				until: Some(event_seq),
				guest: None,
				depth: Some(0),
				json: false,
			}),
		)
		.unwrap();
		assert!(until_text.contains("NotReproduced"), "{until_text}");
		assert!(until_text.contains("View"), "{until_text}");
		assert!(until_text.contains("1 more below"), "{until_text}");

		let until_json = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: id,
				until: Some(event_seq),
				guest: None,
				depth: Some(1),
				json: true,
			}),
		)
		.unwrap();
		let until_val: serde_json::Value = serde_json::from_str(&until_json).unwrap();
		assert_eq!(until_val["outcome"]["status"], "not_reproduced");
		assert_eq!(until_val["tree"]["root"]["children"][0]["text"], "Press me");
	}

	#[test]
	fn debug_replay_and_show_error_on_missing_guest_and_corrupt_trace() {
		let dir = tempfile::tempdir().unwrap();
		let guest = wat_guest_bytes();
		let trace = sample_trace(&guest);
		let store = TraceStore::at_root(dir.path());
		let id = store.save(&encode(&trace).unwrap(), None).unwrap();

		// `trace show` succeeds without guest and falls back to wire node id.
		let show = report_at(
			dir.path(),
			Some(DebugCommand::Trace {
				command: TraceCommand::Show {
					trace: id.clone(),
					json: false,
					inputs: 20,
				},
			}),
		)
		.unwrap();
		assert!(show.contains("wire node #2"), "{show}");

		// `replay` fails when guest is missing.
		let missing_guest_err = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: id,
				until: None,
				guest: None,
				depth: None,
				json: false,
			}),
		)
		.unwrap_err()
		.to_string();
		assert!(
			missing_guest_err.contains(&sha256_hex(&guest)),
			"{missing_guest_err}"
		);

		// Corrupt trace file fails cleanly in `show`, `replay`, and `traces`.
		let corrupt_path = store.trace_path("corrupt");
		std::fs::write(&corrupt_path, b"not-a-valid-lktrace").unwrap();

		let corrupt_show = report_at(
			dir.path(),
			Some(DebugCommand::Trace {
				command: TraceCommand::Show {
					trace: "corrupt".to_owned(),
					json: false,
					inputs: 20,
				},
			}),
		)
		.unwrap_err();
		assert!(
			corrupt_show.to_string().contains("decoding trace"),
			"{corrupt_show}"
		);

		let corrupt_replay = report_at(
			dir.path(),
			Some(DebugCommand::Replay {
				trace: corrupt_path.to_str().unwrap().to_owned(),
				until: None,
				guest: None,
				depth: None,
				json: false,
			}),
		)
		.unwrap_err();
		assert!(
			corrupt_replay.to_string().contains("decoding trace"),
			"{corrupt_replay}"
		);

		let corrupt_list =
			report_at(dir.path(), Some(DebugCommand::Traces { json: false })).unwrap_err();
		assert!(
			corrupt_list.to_string().contains("decoding trace"),
			"{corrupt_list}"
		);
	}
}
