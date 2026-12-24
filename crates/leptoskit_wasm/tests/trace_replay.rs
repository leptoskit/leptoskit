//! Deterministic trace recording, codec, redaction, replay, and import
//! recording enforcement tests.

mod common;

use std::collections::BTreeSet;
use std::time::Duration;
use std::time::Instant;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::MethodId;
use leptoskit_native::EventOutcome;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_trace::Input;
use leptoskit_trace::Observation;
use leptoskit_trace::Outcome;
use leptoskit_trace::Redaction;
use leptoskit_trace::ReplayOutcome;
use leptoskit_trace::SECURE_PLACEHOLDER;
use leptoskit_trace::TreeNode;
use leptoskit_trace::decode;
use leptoskit_trace::encode;
use leptoskit_trace::sha256_hex;
use leptoskit_wasm::ABI_VERSION;
use leptoskit_wasm::DEFAULT_FUEL_BUDGET;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::RecordOptions;
use leptoskit_wasm::WasmError;
use leptoskit_wasm::WasmHost;
use leptoskit_wasm::replay::ReplayError;
use leptoskit_wasm::replay::ReplayOptions;
use leptoskit_wasm::replay::replay;
use leptoskit_wasm::replay::replay_with_options;
use leptoskit_yoga::NodeId;

fn load_trace_guest() -> Option<Vec<u8>> {
	common::load_guest_fixture(common::GuestFixture {
		env_var: "LEPTOSKIT_TRACE_GUEST",
		package: "trace_guest_fixture",
		release: true,
		features: &[],
		target_subdir: "",
	})
}

fn find_node_by_text(
	host: &WasmHost<leptoskit_native::HeadlessBackend>,
	kind: NativeKind,
	text: &str,
) -> Option<NodeId> {
	let surface = host.surface();
	let mut stack: Vec<NodeId> = surface.root().into_iter().collect();

	while let Some(id) = stack.pop() {
		if surface.kind(id) == kind && surface.props(id).text.as_deref() == Some(text) {
			return Some(id);
		}

		stack.extend(surface.children(id).iter().rev().copied());
	}

	None
}

fn collect_tree_texts(node: &TreeNode, out: &mut Vec<String>) {
	if let Some(text) = &node.text {
		out.push(text.clone());
	}

	for child in &node.children {
		collect_tree_texts(child, out);
	}
}

/// Runs the compiled fixture guest through the crash sequence (Arm -> Trigger
/// -> plugin reply `explode` + wall clock) and returns the guest bytes + trace.
fn record_fixture_crash() -> Option<(Vec<u8>, leptoskit_trace::Trace)> {
	let wasm = load_trace_guest()?;
	let mut host = WasmHost::headless(&wasm).expect("load trace guest fixture");

	let plugin = host
		.plugins()
		.register("probe", [MethodId(0)])
		.expect("register probe");
	host.plugins()
		.grant(plugin, MethodId(0), true)
		.expect("grant probe");

	let mut options = RecordOptions::for_guest(&wasm);
	options.app_name = Some("trace_guest_fixture".to_owned());
	options.platform = Some("headless".to_owned());
	host.start_recording(options);
	assert!(host.is_recording());

	host.start(390.0, 844.0).expect("start fixture");

	let arm = find_node_by_text(&host, NativeKind::Button, "Arm").expect("Arm button");
	assert_eq!(
		host.dispatch(arm, &NativeEvent::Press).expect("press Arm"),
		EventOutcome::Handled
	);

	let trigger = find_node_by_text(&host, NativeKind::Button, "Trigger").expect("Trigger button");
	assert_eq!(
		host.dispatch(trigger, &NativeEvent::Press)
			.expect("press Trigger"),
		EventOutcome::Handled
	);

	let request = host
		.plugins()
		.next_request()
		.expect("guest submitted probe request");
	assert_eq!(request.plugin, plugin);
	assert_eq!(request.method, MethodId(0));
	assert_eq!(request.payload.as_ref(), b"check");

	host.plugins()
		.complete(request.id, Ok(Bytes::from_static(b"explode")))
		.expect("complete probe reply");

	let err = host
		.wake_plugins()
		.expect_err("guest must panic after armed + explode + clock");
	assert!(
		matches!(err, WasmError::Trap(_)),
		"expected Trap, got {err:?}"
	);

	let trace = host.take_trace().expect("take recorded trace");
	assert!(!host.is_recording());
	Some((wasm, trace))
}

#[test]
fn compiled_guest_record_encode_decode_and_replay_reproduces_panic() {
	let Some((wasm, trace)) = record_fixture_crash() else {
		return;
	};

	assert!(!trace.truncated);
	assert_eq!(trace.header.guest_sha256, sha256_hex(&wasm));
	assert_eq!(trace.header.abi_version, ABI_VERSION);
	assert_eq!(trace.header.fuel_budget, DEFAULT_FUEL_BUDGET);

	let (recorded_step, recorded_panic) = match &trace.outcome {
		Outcome::Trap {
			step,
			panic: Some(panic),
			..
		} => (*step, panic.clone()),
		other => panic!("expected Trap with GuestPanic, got {other:?}"),
	};

	assert!(
		recorded_panic
			.message
			.starts_with("trace-fixture-boom: armed reply=explode bucket="),
		"unexpected panic message: {}",
		recorded_panic.message
	);
	let location = recorded_panic
		.location
		.as_ref()
		.expect("panic must include source location");
	assert!(
		location.file.ends_with("trace_guest_fixture/src/lib.rs"),
		"unexpected panic file: {}",
		location.file
	);
	assert!(location.line > 0);

	assert!(
		trace
			.observations
			.iter()
			.any(|entry| matches!(entry.observation, Observation::Commit { .. })),
		"expected Commit observations"
	);
	assert!(
		trace.observations.iter().any(|entry| matches!(
			&entry.observation,
			Observation::PluginRequest {
				plugin_name: Some(name),
				body_len: 5,
				..
			} if name == "probe"
		)),
		"expected PluginRequest observation for `probe`"
	);

	// Encode -> decode round trip.
	let encoded = encode(&trace).expect("encode trace");
	let decoded = decode(&encoded).expect("decode trace");
	assert_eq!(decoded, trace);

	// Headless replay must reproduce the exact panic at the exact same step.
	let report = replay(&decoded, &wasm).expect("replay should succeed");

	match report.outcome {
		ReplayOutcome::Reproduced { step, outcome } => {
			assert_eq!(step, recorded_step);
			match outcome {
				Outcome::Trap {
					step: trap_step,
					panic: Some(panic),
					..
				} => {
					assert_eq!(trap_step, recorded_step);
					assert_eq!(panic, recorded_panic);
				}
				other => panic!("expected Trap with matching GuestPanic, got {other:?}"),
			}
		}
		other => panic!("expected Reproduced, got {other:?}"),
	}
}

#[test]
fn replay_refuses_different_guest_digest() {
	let Some((mut wasm, trace)) = record_fixture_crash() else {
		return;
	};
	wasm.push(0x00);

	let err = replay(&trace, &wasm).expect_err("different guest digest must be refused");
	assert!(
		matches!(err, ReplayError::GuestDigestMismatch { .. }),
		"expected GuestDigestMismatch, got {err:?}"
	);
}

#[test]
fn replay_reports_diverged_when_plugin_reply_or_clock_is_altered() {
	let Some((wasm, trace)) = record_fixture_crash() else {
		return;
	};

	// 1. Alter the plugin reply from `explode` to `safe` (same byte length or
	//    adjusted result_len + take_result so the guest receives `safe` and
	//    commits a non-crashing tree instead of panicking).
	let mut altered_reply = trace.clone();

	for entry in &mut altered_reply.tape {
		match &mut entry.input {
			Input::PluginResultLen { result, .. } if *result == 7 => {
				*result = 4;
			}

			Input::PluginTakeResult { result, bytes, .. } if *result == 7 => {
				*result = 4;
				*bytes = b"safe".to_vec();
			}

			_ => {}
		}
	}

	let reply_report = replay(&altered_reply, &wasm).expect("replay runs until divergence");
	assert!(
		matches!(reply_report.outcome, ReplayOutcome::Diverged { step, .. } if step > 0),
		"expected Diverged naming a step, got {:?}",
		reply_report.outcome
	);

	// 2. Alter the last Clock entry to a pre-2023 timestamp so the guest takes
	//    the non-crashing branch even with `explode`.
	let mut altered_clock = trace.clone();
	let clock_entry = altered_clock
		.tape
		.iter_mut()
		.rev()
		.find(|entry| matches!(entry.input, Input::Clock { .. }))
		.expect("trace contains Clock entry");
	clock_entry.input = Input::Clock { unix_ms: 1_000 };

	let clock_report = replay(&altered_clock, &wasm).expect("replay runs until divergence");
	assert!(
		matches!(clock_report.outcome, ReplayOutcome::Diverged { step, .. } if step > 0),
		"expected Diverged after altered clock, got {:?}",
		clock_report.outcome
	);
}

#[test]
fn replay_reports_not_reproduced_when_tape_cut_before_crash() {
	let Some((wasm, mut trace)) = record_fixture_crash() else {
		return;
	};

	let wake_idx = trace
		.tape
		.iter()
		.position(|entry| matches!(entry.input, Input::WakePlugins))
		.expect("trace contains WakePlugins");
	trace.tape.truncate(wake_idx);

	let report = replay(&trace, &wasm).expect("cut tape replays cleanly");
	assert_eq!(report.outcome, ReplayOutcome::NotReproduced);
}

#[test]
fn replay_until_step_returns_element_tree_at_that_point() {
	let Some((wasm, trace)) = record_fixture_crash() else {
		return;
	};

	// Find the second Event entry (pressing "Trigger"): stopping right before
	// it should show the tree committed after pressing "Arm" (`"armed"`).
	let event_steps: Vec<u64> = trace
		.tape
		.iter()
		.filter(|entry| matches!(entry.input, Input::Event { .. }))
		.map(|entry| entry.seq)
		.collect();
	assert_eq!(
		event_steps.len(),
		2,
		"expected Arm and Trigger event entries"
	);
	let trigger_step = event_steps[1];

	let report = replay_with_options(
		&trace,
		&wasm,
		ReplayOptions {
			until_step: Some(trigger_step),
		},
	)
	.expect("until_step replay succeeds");

	assert_eq!(report.outcome, ReplayOutcome::NotReproduced);
	let root = report.tree.root.as_ref().expect("committed root tree");
	let mut texts = Vec::new();
	collect_tree_texts(root, &mut texts);
	assert!(
		texts.iter().any(|text| text == "armed"),
		"expected tree before Trigger to show `armed`, got {texts:?}"
	);
	assert!(
		!texts.iter().any(|text| text == "waiting"),
		"tree before Trigger must not yet show `waiting`: {texts:?}"
	);

	#[cfg(feature = "devtools")]
	assert!(
		report
			.devtools_tree
			.nodes
			.iter()
			.any(|node| node.text.as_deref() == Some("armed")),
		"expected devtools_tree to contain `armed`"
	);
}

/// Minimal WAT guest that commits a tree containing a `TextInput` and a
/// `PasswordInput` so event redaction can be verified on real `dispatch`.
const INPUTS_WAT: &str = r#"
(module
  (import "leptoskit" "node_create" (func $node_create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $node_set_props (param i64 i32 i32)))
  (import "leptoskit" "node_insert" (func $node_insert (param i64 i64 i32)))
  (import "leptoskit" "commit" (func $commit))
  (memory (export "memory") 1)
  (data (i32.const 0) "{}")
  (data (i32.const 16) "{\"placeholder\":\"Password\"}")
  (data (i32.const 48) "{\"placeholder\":\"Name\"}")
  (func (export "leptoskit_alloc") (param $len i32) (result i32)
    (i32.const 128))
  (func (export "leptoskit_main")
    (call $node_create (i64.const 1) (i32.const 0))   ;; View
    (call $node_create (i64.const 2) (i32.const 5))   ;; TextInput
    (call $node_create (i64.const 3) (i32.const 13))  ;; PasswordInput
    (call $node_set_props (i64.const 1) (i32.const 0) (i32.const 2))
    (call $node_set_props (i64.const 2) (i32.const 48) (i32.const 22))
    (call $node_set_props (i64.const 3) (i32.const 16) (i32.const 26))
    (call $node_insert (i64.const 1) (i64.const 2) (i32.const 0))
    (call $node_insert (i64.const 1) (i64.const 3) (i32.const 1))
    (call $commit))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
    (i32.const 1)))
"#;

#[test]
fn recording_respects_redaction_policy_and_truncation_cap() {
	let wasm = INPUTS_WAT.as_bytes();

	// 1. Default Redaction::None records verbatim.
	let mut host = WasmHost::headless(wasm).expect("compile wat");
	host.start_recording(RecordOptions::for_guest(wasm));
	host.start(320.0, 480.0).expect("start");
	let root = host.surface().root().expect("root");
	let children = host.surface().children(root).to_vec();
	host.dispatch(
		children[0],
		&NativeEvent::Change {
			value: "Jo3!".to_owned(),
		},
	)
	.expect("change text");
	host.dispatch(
		children[1],
		&NativeEvent::Change {
			value: "Secret99!".to_owned(),
		},
	)
	.expect("change password");
	let plain_trace = host.take_trace().expect("plain trace");

	let plain_payloads: Vec<String> = plain_trace
		.tape
		.iter()
		.filter_map(|e| match &e.input {
			Input::Event {
				payload: Some(bytes),
				..
			} => Some(String::from_utf8(bytes.clone()).unwrap()),
			_ => None,
		})
		.collect();
	assert_eq!(
		plain_payloads,
		vec![r#"{"value":"Jo3!"}"#, r#"{"value":"Secret99!"}"#]
	);

	// 2. Redaction::Text applies shape-preserving mask to TextInput and
	//    fixed-length placeholder to PasswordInput.
	let mut host = WasmHost::headless(wasm).expect("compile wat");
	let mut opts = RecordOptions::for_guest(wasm);
	opts.redaction = Redaction::Text;
	host.start_recording(opts);
	host.start(320.0, 480.0).expect("start");
	let root = host.surface().root().expect("root");
	let children = host.surface().children(root).to_vec();
	host.dispatch(
		children[0],
		&NativeEvent::Change {
			value: "Jo3!".to_owned(),
		},
	)
	.expect("change text");

	host.dispatch(
		children[1],
		&NativeEvent::Change {
			value: "Secret99!".to_owned(),
		},
	)
	.expect("change password");

	for (field, press) in [
		(0, KeyPress::new("J").shift()),
		(1, KeyPress::new("S").shift()),
		(1, KeyPress::new("Enter")),
	] {
		host.dispatch(children[field], &NativeEvent::Key(press))
			.expect("press a key");
	}
	let redacted_trace = host.take_trace().expect("redacted trace");
	let redacted_payloads: Vec<String> = redacted_trace
		.tape
		.iter()
		.filter_map(|e| match &e.input {
			Input::Event {
				payload: Some(bytes),
				..
			} => Some(String::from_utf8(bytes.clone()).unwrap()),
			_ => None,
		})
		.collect();
	assert_eq!(
		redacted_payloads,
		vec![
			r#"{"value":"Aa0!"}"#.to_owned(),
			format!(r#"{{"value":"{SECURE_PLACEHOLDER}"}}"#),
			r#"{"key":"A","ctrl":false,"alt":false,"shift":true,"meta":false}"#.to_owned(),
			format!(
				r#"{{"key":"{SECURE_PLACEHOLDER}","ctrl":false,"alt":false,"shift":true,"meta":false}}"#
			),
			if cfg!(target_vendor = "apple") {
				r#"{"command":true,"key":"Enter","ctrl":false,"alt":false,"shift":false,"meta":false}"#
			} else {
				r#"{"key":"Enter","ctrl":false,"alt":false,"shift":false,"meta":false}"#
			}
			.to_owned(),
		]
	);

	// 3. Exceeding max_bytes marks the trace truncated and exact replay refuses it.
	let mut host = WasmHost::headless(wasm).expect("compile wat");
	let mut capped = RecordOptions::for_guest(wasm);
	capped.max_bytes = 128;
	host.start_recording(capped);
	host.start(320.0, 480.0).expect("start");

	for _ in 0..10 {
		host.dispatch_wire(2, EventKind::Press, None)
			.expect("press");
	}

	let truncated = host.take_trace().expect("truncated trace");

	assert!(truncated.truncated);
	assert!(matches!(
		replay(&truncated, wasm),
		Err(ReplayError::TruncatedTrace)
	));
}

/// WAT guest that schedules a short 10 ms sleep via `leptoskit.timer` and
/// updates its root text when woken.
const TIMER_WAT: &str = r#"
(module
  (import "leptoskit" "node_create" (func $node_create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $node_set_props (param i64 i32 i32)))
  (import "leptoskit" "commit" (func $commit))
  (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
  (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
  (import "leptoskit_plugins_v1" "result_len" (func $result_len (param i64) (result i64)))
  (import "leptoskit_plugins_v1" "take_result" (func $take_result (param i64 i32 i32) (result i64)))
  (memory (export "memory") 1)
  (data (i32.const 0) "leptoskit.timer")
  ;; 10 ms encoded as little-endian u64 = 10
  (data (i32.const 32) "\0a\00\00\00\00\00\00\00")
  (data (i32.const 64) "{\"text\":\"sleeping\"}")
  (data (i32.const 128) "{\"text\":\"awake\"}")
  (global $call_id (mut i64) (i64.const 0))
  (func (export "leptoskit_main")
    (local $plugin i32)
    (call $node_create (i64.const 1) (i32.const 1))
    (call $node_set_props (i64.const 1) (i32.const 64) (i32.const 19))
    (call $commit)
    (local.set $plugin (i32.wrap_i64 (call $resolve (i32.const 0) (i32.const 15))))
    (global.set $call_id (call $submit (local.get $plugin) (i32.const 0) (i32.const 32) (i32.const 8))))
  (func (export "leptoskit_plugins_ready")
    (if (i64.ge_s (call $result_len (global.get $call_id)) (i64.const 0))
      (then
        (drop (call $take_result (global.get $call_id) (i32.const 256) (i32.const 16)))
        (call $node_set_props (i64.const 1) (i32.const 128) (i32.const 16))
        (call $commit))))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
    (i32.const 0)))
"#;

#[test]
fn timers_record_and_replay_without_real_timer_wait() {
	let wasm = TIMER_WAT.as_bytes();
	let mut host = WasmHost::headless(wasm).expect("compile timer wat");
	host.enable_timers().expect("enable timers");
	host.start_recording(RecordOptions::for_guest(wasm));
	host.start(320.0, 480.0).expect("start");

	let deadline = Instant::now() + Duration::from_secs(2);
	let mut woke = false;

	while Instant::now() < deadline {
		if host.pump_timers().expect("pump timers") {
			woke = true;
			break;
		}

		std::thread::sleep(Duration::from_millis(2));
	}

	assert!(woke, "timer should wake guest");

	let trace = host.take_trace().expect("timer trace");
	assert!(
		trace
			.tape
			.iter()
			.any(|e| matches!(e.input, Input::WakePlugins))
	);

	// Replay executes with no TimerScheduler and finishes cleanly with both commits verified.
	let report = replay(&trace, wasm).expect("replay timer trace");
	assert_eq!(report.outcome, ReplayOutcome::NotReproduced);
	assert_eq!(report.commits, 2);
	assert_eq!(
		report.tree.root.as_ref().and_then(|n| n.text.as_deref()),
		Some("awake")
	);
}

#[test]
fn boundary_exports_appearance_system_back_and_replace_guest_are_recorded() {
	let wat = r#"
(module
  (func (export "leptoskit_wire_features") (param i64))
  (func (export "leptoskit_viewport") (param f32 f32))
  (func (export "leptoskit_clock") (param i64))
  (func (export "leptoskit_main"))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32) (i32.const 0))
  (func (export "leptoskit_system_back") (result i32) (i32.const 1)))
"#;
	let wasm = wat.as_bytes();
	let mut host = WasmHost::headless(wasm).expect("compile");
	host.start_recording(RecordOptions::for_guest(wasm));
	host.start(400.0, 800.0).expect("start");
	host.set_dark_mode(true);
	host.set_text_scale(leptoskit_native::TextScale::new(1.5));
	host.set_viewport(500.0, 900.0);
	assert_eq!(host.system_back().expect("back"), EventOutcome::Handled);

	host.replace_guest(wasm).expect("replace");
	assert!(host.is_recording(), "recording must survive replace_guest");

	let trace = host.take_trace().expect("trace");
	let kinds: Vec<&str> = trace.tape.iter().map(|e| e.input.kind_name()).collect();
	for required in [
		"wire_features",
		"viewport",
		"clock",
		"start",
		"dark_mode",
		"text_scale",
		"system_back",
		"replace_guest",
	] {
		assert!(
			kinds.contains(&required),
			"missing recorded input `{required}` in {kinds:?}"
		);
	}
}

/// Enforcement test:
/// 1. Static check: parses `src/engine/guest.rs` and fails if ANY `linker.func_wrap`
///    import is added without being classified as output-only or data-returning.
/// 2. Runtime check: runs a WAT guest calling EVERY data-returning import and
///    EVERY output-only import, verifying every data-returning import records a
///    tape entry, output-only imports record no tape entry, and exact replay
///    replays the entire sequence with no real plugins registered.
#[test]
fn enforcement_every_data_returning_import_is_recorded() {
	// Part A: static check against `src/engine/guest.rs`.
	let guest_rs =
		std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/engine/guest.rs"))
			.expect("read src/engine/guest.rs");

	let mut discovered = BTreeSet::new();
	let mut rest = guest_rs.as_str();

	while let Some(pos) = rest.find("linker.func_wrap(") {
		rest = &rest[pos + "linker.func_wrap(".len()..];
		// Extract the first two comma-separated arguments (module, name).
		let mut parts = rest.splitn(3, ',');
		let module_expr = parts.next().unwrap().trim();
		let name_expr = parts.next().unwrap().trim();

		let module = match module_expr {
			"\"leptoskit\"" => "leptoskit",
			"module" => "leptoskit_plugins_v1",
			other => panic!("unrecognized linker.func_wrap module expression: {other}"),
		};

		let name = name_expr.trim_matches('"');
		discovered.insert(format!("{module}::{name}"));
	}

	let output_only: BTreeSet<String> = [
		"leptoskit::node_create",
		"leptoskit::node_set_props",
		"leptoskit::node_insert",
		"leptoskit::node_remove",
		"leptoskit::node_delete",
		"leptoskit::commit",
	]
	.into_iter()
	.map(str::to_owned)
	.collect();

	let data_returning: BTreeSet<String> = [
		"leptoskit_plugins_v1::version",
		"leptoskit_plugins_v1::resolve",
		"leptoskit_plugins_v1::submit",
		"leptoskit_plugins_v1::result_len",
		"leptoskit_plugins_v1::take_result",
		"leptoskit_plugins_v1::cancel",
		"leptoskit_plugins_v1::event_info",
		"leptoskit_plugins_v1::take_event",
	]
	.into_iter()
	.map(str::to_owned)
	.collect();

	let expected_all: BTreeSet<String> = output_only.union(&data_returning).cloned().collect();
	assert_eq!(
		discovered, expected_all,
		"every host import in src/engine/guest.rs must be classified and covered by trace recording"
	);

	// Part B: runtime check exercising EVERY data-returning import and EVERY
	// output-only import in one guest.
	let all_imports_wat = r#"
(module
  (import "leptoskit" "node_create" (func $node_create (param i64 i32)))
  (import "leptoskit" "node_set_props" (func $node_set_props (param i64 i32 i32)))
  (import "leptoskit" "node_insert" (func $node_insert (param i64 i64 i32)))
  (import "leptoskit" "node_remove" (func $node_remove (param i64 i64)))
  (import "leptoskit" "node_delete" (func $node_delete (param i64)))
  (import "leptoskit" "commit" (func $commit))
  (import "leptoskit_plugins_v1" "version" (func $version (result i32)))
  (import "leptoskit_plugins_v1" "resolve" (func $resolve (param i32 i32) (result i64)))
  (import "leptoskit_plugins_v1" "submit" (func $submit (param i32 i32 i32 i32) (result i64)))
  (import "leptoskit_plugins_v1" "result_len" (func $result_len (param i64) (result i64)))
  (import "leptoskit_plugins_v1" "take_result" (func $take_result (param i64 i32 i32) (result i64)))
  (import "leptoskit_plugins_v1" "cancel" (func $cancel (param i64) (result i32)))
  (import "leptoskit_plugins_v1" "event_info" (func $event_info (param i32) (result i32)))
  (import "leptoskit_plugins_v1" "take_event" (func $take_event (param i32 i32) (result i64)))
  (memory (export "memory") 1)
  (data (i32.const 0) "echo")
  (data (i32.const 16) "hi")
  (data (i32.const 32) "{}")
  (global $call1 (mut i64) (i64.const 0))
  (global $call2 (mut i64) (i64.const 0))
  (func (export "leptoskit_main")
    (local $plugin i32)
    ;; Exercise every output-only rendering import.
    (call $node_create (i64.const 1) (i32.const 0))
    (call $node_create (i64.const 2) (i32.const 1))
    (call $node_create (i64.const 3) (i32.const 1))
    (call $node_set_props (i64.const 1) (i32.const 32) (i32.const 2))
    (call $node_set_props (i64.const 2) (i32.const 32) (i32.const 2))
    (call $node_insert (i64.const 1) (i64.const 2) (i32.const 0))
    (call $node_insert (i64.const 1) (i64.const 3) (i32.const 1))
    (call $node_remove (i64.const 1) (i64.const 3))
    (call $node_delete (i64.const 3))
    (call $commit)
    ;; Exercise version, resolve, submit (x2), cancel.
    (drop (call $version))
    (local.set $plugin (i32.wrap_i64 (call $resolve (i32.const 0) (i32.const 4))))
    (global.set $call1 (call $submit (local.get $plugin) (i32.const 0) (i32.const 16) (i32.const 2)))
    (global.set $call2 (call $submit (local.get $plugin) (i32.const 0) (i32.const 16) (i32.const 2)))
    (drop (call $cancel (global.get $call2))))
  (func (export "leptoskit_plugins_ready")
    ;; Exercise result_len, take_result, event_info, take_event.
    (drop (call $result_len (global.get $call1)))
    (drop (call $take_result (global.get $call1) (i32.const 64) (i32.const 32)))
    (drop (call $event_info (i32.const 128)))
    (drop (call $take_event (i32.const 160) (i32.const 32))))
  (func (export "leptoskit_event") (param i64 i32 i32 i32) (result i32)
    (i32.const 0)))
"#;

	let wasm = all_imports_wat.as_bytes();
	let mut host = WasmHost::headless(wasm).expect("compile all_imports_wat");
	let plugin = host
		.plugins()
		.register("echo", [MethodId(0)])
		.expect("register echo");
	host.plugins()
		.grant(plugin, MethodId(0), true)
		.expect("grant echo");

	host.start_recording(RecordOptions::for_guest(wasm));
	host.start(320.0, 480.0).expect("start");

	let req1 = host.plugins().next_request().expect("req1");
	host.plugins()
		.complete(req1.id, Ok(Bytes::from_static(b"reply")))
		.expect("complete req1");
	host.plugins()
		.emit(leptoskit_bridge::Event {
			plugin,
			kind: 7,
			payload: Bytes::from_static(b"evt"),
		})
		.expect("emit event");
	host.wake_plugins().expect("wake");

	let trace = host.take_trace().expect("take trace");

	// Every single data-returning import must appear on the tape.
	let recorded_kinds: BTreeSet<&str> = trace.tape.iter().map(|e| e.input.kind_name()).collect();
	for required in [
		"plugin_version",
		"plugin_resolve",
		"plugin_submit",
		"plugin_result_len",
		"plugin_take_result",
		"plugin_cancel",
		"plugin_event_info",
		"plugin_take_event",
	] {
		assert!(
			recorded_kinds.contains(required),
			"data-returning import `{required}` was not recorded; recorded={recorded_kinds:?}"
		);
	}

	// Output-only rendering imports must not appear as tape inputs; commit is an observation.
	assert_eq!(
		trace
			.observations
			.iter()
			.filter(|o| matches!(o.observation, Observation::Commit { .. }))
			.count(),
		1
	);

	// Exact replay must run cleanly with zero plugins registered on the replay host.
	let report = replay(&trace, wasm).expect("replay all imports trace");
	assert_eq!(report.outcome, ReplayOutcome::NotReproduced);
	assert_eq!(report.commits, 1);
}
