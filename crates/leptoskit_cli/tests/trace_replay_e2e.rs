//! End-to-end test: records a real crash from the compiled `trace_guest_fixture`
//! Wasm guest, saves it through `TraceStore`, and drives the `lk` binary
//! (`lk debug traces`, `lk debug trace show`, `lk debug replay`).

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::MethodId;
use leptoskit_cli::trace_store::TraceStore;
use leptoskit_native::EventOutcome;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_trace::Input;
use leptoskit_trace::Outcome;
use leptoskit_trace::Trace;
use leptoskit_wasm::RecordOptions;
use leptoskit_wasm::WasmError;
use leptoskit_wasm::WasmHost;
use leptoskit_yoga::NodeId;

fn has_wasm32_target() -> bool {
	let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
	let Ok(output) = Command::new(rustc)
		.args([
			"--print",
			"target-libdir",
			"--target",
			"wasm32-unknown-unknown",
		])
		.output()
	else {
		return false;
	};

	if !output.status.success() {
		return false;
	}

	let libdir = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
	std::fs::read_dir(&libdir).is_ok_and(|mut entries| {
		entries.any(|entry| {
			entry.is_ok_and(|item| {
				let path = item.path();
				item.file_name()
					.into_string()
					.is_ok_and(|name| name.starts_with("libcore"))
					&& path
						.extension()
						.is_some_and(|ext| ext.eq_ignore_ascii_case("rlib"))
			})
		})
	})
}

fn load_trace_guest_fixture() -> Option<Vec<u8>> {
	if let Ok(path) = std::env::var("LEPTOSKIT_TRACE_GUEST")
		&& !path.is_empty()
	{
		return Some(
			std::fs::read(&path).unwrap_or_else(|err| {
				panic!("failed to read LEPTOSKIT_TRACE_GUEST ({path}): {err}")
			}),
		);
	}

	if !has_wasm32_target() {
		assert!(
			std::env::var_os("CI").is_none(),
			"CI requires target `wasm32-unknown-unknown` (or `LEPTOSKIT_TRACE_GUEST`) to run \
			 `trace_guest_fixture` end-to-end test"
		);
		eprintln!(
			"skipping `trace_guest_fixture` end-to-end test: rustc target `wasm32-unknown-unknown` \
			 is not installed"
		);

		return None;
	}

	let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.and_then(Path::parent)
		.expect("workspace root");
	let base_target = std::env::var_os("CARGO_TARGET_DIR")
		.map_or_else(|| workspace_root.join("target"), PathBuf::from);
	let fixture_target = base_target.join("guest-fixtures");

	let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
	let output = Command::new(cargo)
		.current_dir(workspace_root)
		.args([
			"build",
			"--locked",
			"--target",
			"wasm32-unknown-unknown",
			"--package",
			"trace_guest_fixture",
			"--release",
		])
		.arg("--target-dir")
		.arg(&fixture_target)
		.output()
		.expect("invoke cargo build for trace_guest_fixture");
	assert!(
		output.status.success(),
		"failed to build trace_guest_fixture:\nstdout:\n{}\nstderr:\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);

	let wasm_path = fixture_target
		.join("wasm32-unknown-unknown")
		.join("release")
		.join("trace_guest_fixture.wasm");
	Some(
		std::fs::read(&wasm_path)
			.unwrap_or_else(|err| panic!("failed to read {}: {err}", wasm_path.display())),
	)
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

fn record_fixture_crash() -> Option<(Vec<u8>, Trace)> {
	let wasm = load_trace_guest_fixture()?;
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

	let trace = host.take_trace().expect("take trace");
	Some((wasm, trace))
}

fn run_lk(dir: &Path, args: &[&str]) -> std::process::Output {
	Command::new(env!("CARGO_BIN_EXE_lk"))
		.args(args)
		.current_dir(dir)
		.stdin(Stdio::null())
		.output()
		.expect("run lk")
}

#[test]
fn end_to_end_fixture_crash_saved_and_replayed_with_lk_debug() {
	let Some((wasm, trace)) = record_fixture_crash() else {
		return;
	};

	let (recorded_step, panic_file_line) = match &trace.outcome {
		Outcome::Trap {
			step,
			panic: Some(panic),
			..
		} => {
			let loc = panic.location.as_ref().expect("panic location");
			(*step, format!("{}:{}", loc.file, loc.line))
		}
		other => panic!("expected Trap with GuestPanic, got {other:?}"),
	};

	let project = tempfile::tempdir().unwrap();
	std::fs::write(
		project.path().join("leptoskit.toml"),
		"[app]\nname = \"trace_guest_fixture\"\n",
	)
	.unwrap();
	let store = TraceStore::at_root(project.path());
	let id = store.save_trace(&trace, Some(&wasm)).unwrap();

	// 1. `lk debug traces`
	let traces_out = run_lk(project.path(), &["debug", "traces"]);
	assert!(
		traces_out.status.success(),
		"stderr: {}",
		String::from_utf8_lossy(&traces_out.stderr)
	);
	let traces_stdout = String::from_utf8_lossy(&traces_out.stdout);
	assert!(traces_stdout.contains(&id), "{traces_stdout}");
	assert!(traces_stdout.contains(&panic_file_line), "{traces_stdout}");

	// 2. `lk debug trace show <id>`
	let show_out = run_lk(project.path(), &["debug", "trace", "show", &id]);
	assert!(
		show_out.status.success(),
		"stderr: {}",
		String::from_utf8_lossy(&show_out.stderr)
	);
	let show_stdout = String::from_utf8_lossy(&show_out.stdout);
	assert!(show_stdout.contains("trace-fixture-boom"), "{show_stdout}");
	assert!(show_stdout.contains(&panic_file_line), "{show_stdout}");
	assert!(
		show_stdout.contains("press on Button \"Arm\""),
		"{show_stdout}"
	);
	assert!(
		show_stdout.contains("press on Button \"Trigger\""),
		"{show_stdout}"
	);

	// 3. `lk debug replay <id>` reports Reproduced with step and file:line.
	let replay_out = run_lk(project.path(), &["debug", "replay", &id]);
	assert!(
		replay_out.status.success(),
		"stderr: {}",
		String::from_utf8_lossy(&replay_out.stderr)
	);
	let replay_stdout = String::from_utf8_lossy(&replay_out.stdout);
	assert!(
		replay_stdout.contains(&format!("Reproduced at step {recorded_step}")),
		"{replay_stdout}"
	);
	assert!(
		replay_stdout.contains(&format!("last_step: {recorded_step})")),
		"{replay_stdout}"
	);
	assert!(replay_stdout.contains(&panic_file_line), "{replay_stdout}");

	println!(
		"=== lk debug trace show ===\n{show_stdout}\n=== lk debug replay ===\n{replay_stdout}"
	);

	// 4. `lk debug replay <id> --json`
	let replay_json_out = run_lk(project.path(), &["debug", "replay", &id, "--json"]);
	assert!(replay_json_out.status.success());
	let json_val: serde_json::Value =
		serde_json::from_slice(&replay_json_out.stdout).expect("valid JSON");
	assert_eq!(json_val["outcome"]["status"], "reproduced");
	assert_eq!(json_val["outcome"]["detail"]["step"], recorded_step);
	assert_eq!(json_val["last_step"], recorded_step);
	let json_file = json_val["outcome"]["detail"]["outcome"]["data"]["panic"]["location"]["file"]
		.as_str()
		.unwrap();

	let json_line = json_val["outcome"]["detail"]["outcome"]["data"]["panic"]["location"]["line"]
		.as_u64()
		.unwrap();
	assert_eq!(format!("{json_file}:{json_line}"), panic_file_line);

	// 5. `lk debug replay <id> --until <trigger_step>` shows the tree before Trigger.
	let trigger_step = trace
		.tape
		.iter()
		.filter(|entry| matches!(entry.input, Input::Event { .. }))
		.nth(1)
		.expect("second Event entry (Trigger)")
		.seq;
	let until_arg = trigger_step.to_string();
	let until_out = run_lk(
		project.path(),
		&["debug", "replay", &id, "--until", &until_arg],
	);
	assert!(until_out.status.success());
	let until_stdout = String::from_utf8_lossy(&until_out.stdout);
	assert!(until_stdout.contains("NotReproduced"), "{until_stdout}");
	assert!(until_stdout.contains("\"armed\""), "{until_stdout}");

	// 6. Missing trace returns non-zero exit code.
	let missing_out = run_lk(project.path(), &["debug", "replay", "missing-trace"]);
	assert!(!missing_out.status.success());
}
