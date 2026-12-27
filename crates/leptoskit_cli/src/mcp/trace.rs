//! The trace MCP tools: list recorded `.lktrace` crashes, inspect their
//! header/outcome/inputs, replay them deterministically, and inspect the
//! element tree before any step.
//!
//! All outputs are bounded for an agent's context window (trace counts, trailing
//! inputs, tree depth, node count, and string lengths), and report explicitly
//! when output was cut.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;
use serde_json::json;

use crate::debug::format_trace_replay_text;
use crate::debug::format_trace_show_text;
use crate::debug::format_traces_text;
use crate::debug::list_traces_report;
use crate::debug::replay_trace_report;
use crate::debug::show_trace_report;

/// Default maximum number of traces returned by `trace_list`.
const DEFAULT_LIST_LIMIT: usize = 20;
/// Hard ceiling on traces returned by `trace_list`.
const MAX_LIST_LIMIT: usize = 50;
/// Default number of trailing inputs returned by `trace_show`.
const DEFAULT_INPUTS: usize = 20;
/// Hard ceiling on trailing inputs returned by `trace_show`.
const MAX_INPUTS: usize = 50;
/// Default tree depth printed by `trace_inspect`.
const DEFAULT_DEPTH: usize = 4;
/// Hard ceiling on tree depth printed by `trace_inspect`.
const MAX_DEPTH: usize = 12;
/// Maximum number of tree nodes printed by `trace_inspect`.
const MAX_TREE_NODES: usize = 250;
/// Maximum characters kept for quoted texts/payloads/messages.
const MAX_TEXT: usize = 60;
/// Maximum characters kept for outcome/divergence messages.
const MAX_MESSAGE_TEXT: usize = 200;

/// Tool names routed to this module by the MCP dispatcher.
pub(super) const NAMES: &[&str] = &["trace_list", "trace_show", "trace_replay", "trace_inspect"];

/// Tool schemas advertised in `tools/list`.
pub(super) fn tools() -> Vec<Value> {
	vec![
		json!({
			"name": "trace_list",
			"description": "Lists recorded native guest traces in `.leptoskit/traces/`, newest \
				first, with app, platform, outcome summary, input count, and whether the matching \
				guest binary is cached.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"limit": {
						"type": "integer",
						"minimum": 1,
						"description": format!(
							"Maximum traces to return (default {DEFAULT_LIST_LIMIT}, capped at {MAX_LIST_LIMIT})."
						),
					},
				},
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "trace_show",
			"description": "Shows a recorded trace's outcome (including panic message and \
				file:line:column), header metadata, observation counts, and the last N inputs in \
				plain words. Resolves event targets to kind/text/component/source when the cached \
				guest allows replay.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"trace": {
						"type": "string",
						"description": "Trace id from trace_list, or path to a .lktrace file.",
					},
					"inputs": {
						"type": "integer",
						"minimum": 0,
						"description": format!(
							"How many trailing inputs to describe (default {DEFAULT_INPUTS}, capped at {MAX_INPUTS})."
						),
					},
				},
				"required": ["trace"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "trace_replay",
			"description": "Replays a recorded native guest trace headlessly and reports whether \
				it Reproduced (with step and panic location), Diverged (with step, expected, and \
				found), or NotReproduced.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"trace": {
						"type": "string",
						"description": "Trace id from trace_list, or path to a .lktrace file.",
					},
					"guest": {
						"type": "string",
						"description": "Optional path to the guest .wasm module if not cached in .leptoskit/traces/guests/.",
					},
				},
				"required": ["trace"],
				"additionalProperties": false,
			},
		}),
		json!({
			"name": "trace_inspect",
			"description": "Replays a recorded native guest trace up to before `step` and prints \
				the committed element tree at that moment, bounded by `depth` and node limits.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"trace": {
						"type": "string",
						"description": "Trace id from trace_list, or path to a .lktrace file.",
					},
					"step": {
						"type": "integer",
						"minimum": 0,
						"description": "Stop before executing this tape sequence number.",
					},
					"depth": {
						"type": "integer",
						"minimum": 0,
						"description": format!(
							"How many tree levels to print (default {DEFAULT_DEPTH}, capped at {MAX_DEPTH})."
						),
					},
					"guest": {
						"type": "string",
						"description": "Optional path to the guest .wasm module if not cached in .leptoskit/traces/guests/.",
					},
				},
				"required": ["trace", "step"],
				"additionalProperties": false,
			},
		}),
	]
}

/// Dispatches one trace tool using the current working directory.
pub(super) fn call(name: &str, arguments: &Value) -> Value {
	let root = std::env::current_dir().unwrap_or_default();
	call_at(&root, name, arguments)
}

/// Dispatches one trace tool rooted at `start` (or its nearest project root).
pub(super) fn call_at(start: &Path, name: &str, arguments: &Value) -> Value {
	let result = match name {
		"trace_list" => trace_list(start, arguments),
		"trace_show" => trace_show(start, arguments),
		"trace_replay" => trace_replay(start, arguments),
		"trace_inspect" => trace_inspect(start, arguments),
		other => Err(format!("unknown tool {other:?}")),
	};

	match result {
		Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
		Err(error) => json!({
			"content": [{"type": "text", "text": error}],
			"isError": true,
		}),
	}
}

fn trace_list(start: &Path, arguments: &Value) -> Result<String, String> {
	let requested = arguments
		.get("limit")
		.and_then(Value::as_u64)
		.map_or(DEFAULT_LIST_LIMIT, |n| {
			usize::try_from(n).unwrap_or(usize::MAX)
		});
	let capped = requested.min(MAX_LIST_LIMIT);
	let report = list_traces_report(start, Some(capped)).map_err(|err| err.to_string())?;
	let mut text = format_traces_text(&report, Some(MAX_TEXT));

	if requested > MAX_LIST_LIMIT && !report.truncated {
		let _ = write!(text, "\n(limit capped at {MAX_LIST_LIMIT})");
	}

	Ok(text)
}

fn trace_show(start: &Path, arguments: &Value) -> Result<String, String> {
	let trace_ref = required_string(arguments, "trace")?;
	let requested = arguments
		.get("inputs")
		.and_then(Value::as_u64)
		.map_or(DEFAULT_INPUTS, |n| usize::try_from(n).unwrap_or(usize::MAX));
	let capped = requested.min(MAX_INPUTS);

	let report = show_trace_report(start, trace_ref, capped, Some(MAX_TEXT))
		.map_err(|err| err.to_string())?;
	let mut text = format_trace_show_text(&report, Some(MAX_MESSAGE_TEXT));

	if requested > MAX_INPUTS {
		let _ = write!(
			text,
			"\n(inputs capped at {MAX_INPUTS}; showing last {} of {})",
			report.shown_inputs, report.total_inputs
		);
	} else if report.inputs_truncated {
		let _ = write!(
			text,
			"\n(showing last {} of {} inputs; pass a larger inputs value up to {MAX_INPUTS})",
			report.shown_inputs, report.total_inputs
		);
	}

	Ok(text)
}

fn trace_replay(start: &Path, arguments: &Value) -> Result<String, String> {
	let trace_ref = required_string(arguments, "trace")?;
	let guest = optional_string(arguments, "guest").map(Path::new);
	let report =
		replay_trace_report(start, trace_ref, None, guest).map_err(|err| err.to_string())?;
	Ok(format_trace_replay_text(
		&report,
		None,
		Some(MAX_MESSAGE_TEXT),
		None,
		false,
	))
}

fn trace_inspect(start: &Path, arguments: &Value) -> Result<String, String> {
	let trace_ref = required_string(arguments, "trace")?;
	let step = arguments
		.get("step")
		.and_then(Value::as_u64)
		.ok_or("trace_inspect needs an integer `step`")?;
	let requested_depth = arguments
		.get("depth")
		.and_then(Value::as_u64)
		.map_or(DEFAULT_DEPTH, |n| usize::try_from(n).unwrap_or(usize::MAX));
	let capped_depth = requested_depth.min(MAX_DEPTH);
	let guest = optional_string(arguments, "guest").map(Path::new);

	let report =
		replay_trace_report(start, trace_ref, Some(step), guest).map_err(|err| err.to_string())?;
	let mut text = format_trace_replay_text(
		&report,
		Some(capped_depth),
		Some(MAX_TEXT),
		Some(MAX_TREE_NODES),
		true,
	);

	if requested_depth > MAX_DEPTH {
		let _ = write!(text, "\n(depth capped at {MAX_DEPTH})");
	}

	Ok(text)
}

fn required_string<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, String> {
	arguments
		.get(name)
		.and_then(Value::as_str)
		.filter(|value| !value.trim().is_empty())
		.ok_or_else(|| format!("missing required `{name}` argument"))
}

fn optional_string<'a>(arguments: &'a Value, name: &str) -> Option<&'a str> {
	arguments
		.get(name)
		.and_then(Value::as_str)
		.filter(|value| !value.trim().is_empty())
}

#[cfg(test)]
mod tests {
	use leptoskit_trace::Input;
	use leptoskit_wasm::EventKind;
	use leptoskit_wasm::RecordOptions;
	use leptoskit_wasm::WasmHost;

	use super::*;
	use crate::debug::crash_on_press_wasm_for_test;
	use crate::trace_store::TraceStore;

	fn setup_project() -> (tempfile::TempDir, String, u64) {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(
			dir.path().join("leptoskit.toml"),
			"[app]\nname = \"demo\"\n",
		)
		.unwrap();
		std::fs::create_dir_all(dir.path().join("src")).unwrap();

		let guest = crash_on_press_wasm_for_test(
			br#"{"text":"Tap me","source_location":"src/screen.rs:8:9","component":"Card"}"#,
			br#"{"message":"card tap panicked","file":"src/screen.rs","line":8,"column":9}"#,
		);
		let mut host = WasmHost::headless(&guest).unwrap();
		let mut opts = RecordOptions::for_guest(&guest);
		opts.app_name = Some("demo".to_owned());
		opts.platform = Some("ios".to_owned());
		host.start_recording(opts);
		host.start(390.0, 844.0).unwrap();
		let _ = host.dispatch_wire(2, EventKind::Press, None);

		let trace = host.take_trace().unwrap();

		let event_seq = trace
			.tape
			.iter()
			.find(|entry| matches!(entry.input, Input::Event { .. }))
			.unwrap()
			.seq;

		let store = TraceStore::at_root(dir.path());
		let id = store.save_trace(&trace, Some(&guest)).unwrap();
		(dir, id, event_seq)
	}

	fn text(result: &Value) -> &str {
		result["content"][0]["text"].as_str().unwrap()
	}

	fn is_error(result: &Value) -> bool {
		result["isError"].as_bool().unwrap_or(false)
	}

	#[test]
	fn trace_mcp_tools_list_show_replay_and_inspect() {
		let (project, id, event_seq) = setup_project();
		let nested = project.path().join("src");

		let listed = call_at(&nested, "trace_list", &json!({}));
		assert!(!is_error(&listed), "{listed}");
		assert!(text(&listed).contains(&id));
		assert!(text(&listed).contains("demo (ios)"));

		let shown = call_at(&nested, "trace_show", &json!({"trace": id, "inputs": 2}));
		assert!(!is_error(&shown), "{shown}");
		assert!(text(&shown).contains("card tap panicked"));
		assert!(text(&shown).contains("src/screen.rs:8:9"));
		assert!(text(&shown).contains("Button \"Tap me\" (<Card> at src/screen.rs:8:9)"));
		assert!(text(&shown).contains("showing last 2 of"));

		let replayed = call_at(&nested, "trace_replay", &json!({"trace": id}));
		assert!(!is_error(&replayed), "{replayed}");
		assert!(text(&replayed).contains("Reproduced at step"));
		assert!(text(&replayed).contains("src/screen.rs:8:9"));

		let inspected = call_at(
			&nested,
			"trace_inspect",
			&json!({"trace": id, "step": event_seq, "depth": 0}),
		);
		assert!(!is_error(&inspected), "{inspected}");
		assert!(text(&inspected).contains("View"));
		assert!(text(&inspected).contains("1 more below"));

		let full_inspected = call_at(
			&nested,
			"trace_inspect",
			&json!({"trace": id, "step": event_seq, "depth": 4}),
		);
		assert!(!is_error(&full_inspected), "{full_inspected}");
		assert!(text(&full_inspected).contains("Button \"Tap me\" <Card>"));
	}

	#[test]
	fn trace_mcp_tools_report_errors_cleanly() {
		let (project, id, _) = setup_project();
		let nested = project.path().join("src");

		let missing_trace = call_at(&nested, "trace_show", &json!({"trace": "nope"}));
		assert!(is_error(&missing_trace));
		assert!(text(&missing_trace).contains("not found"));

		let missing_arg = call_at(&nested, "trace_inspect", &json!({"trace": id}));
		assert!(is_error(&missing_arg));
		assert!(text(&missing_arg).contains("step"));
	}
}
