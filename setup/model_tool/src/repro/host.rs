//! Host orchestration for cross-architecture and Wasm32 reproducibility checks.
//!
//! Runs the portable kernel across thread counts (`1`, `2`, `4`) on the host CPU,
//! compiles or loads the `wasm32-unknown-unknown` guest probe, executes it inside
//! Wasmtime while tracking peak linear memory and wall timings, and verifies
//! bit-for-bit digest identity across every stage and pin.
use super::{SuiteReport, compare_reports, evaluate_suite, verify_pins};
use crate::{
	bench::load_average,
	evaluate::peak_rss_kib,
	failure::{Code, Failure, Result},
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
	env, fs,
	path::{Path, PathBuf},
	process::Command,
	sync::{Mutex, OnceLock},
	time::Instant,
};
use wasmtime::{Caller, Config, Engine, Linker, Module, ResourceLimiter, Store};

/// Environment variable pointing to a pre-built `wasm_repro.wasm` binary.
pub const WASM_ENV: &str = "LEPTOSKIT_MODEL_WASM_REPRO";
/// Thread counts verified for zero-drift host parallelism.
pub const THREAD_COUNTS: [usize; 3] = [1, 2, 4];

/// Timing for one thread-count run on the host CPU.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTiming {
	pub threads: usize,
	pub elapsed_ms: f64,
}

/// Result and resource measurements of one Wasm32 execution in Wasmtime.
#[derive(Clone, Debug)]
pub struct WasmRun {
	pub report: SuiteReport,
	pub module_bytes: usize,
	pub compile_ms: f64,
	pub run_ms: f64,
	pub initial_memory_bytes: usize,
	pub peak_memory_bytes: usize,
}

struct GuestState {
	output: Vec<u8>,
	limiter: MemoryTracker,
}

struct MemoryTracker {
	peak_bytes: usize,
}

impl ResourceLimiter for MemoryTracker {
	fn memory_growing(
		&mut self,
		current: usize,
		desired: usize,
		_maximum: Option<usize>,
	) -> wasmtime::Result<bool> {
		self.peak_bytes = self.peak_bytes.max(current).max(desired);
		Ok(true)
	}

	fn table_growing(
		&mut self,
		_current: usize,
		_desired: usize,
		_maximum: Option<usize>,
	) -> wasmtime::Result<bool> {
		Ok(true)
	}
}

fn cache() -> &'static Mutex<Option<Vec<u8>>> {
	static CACHE: OnceLock<Mutex<Option<Vec<u8>>>> = OnceLock::new();
	CACHE.get_or_init(|| Mutex::new(None))
}

fn check_failed(message: impl Into<String>, next: impl Into<String>) -> Failure {
	Failure::new(Code::CheckFailed, message, next)
}

/// Checks whether the `wasm32-unknown-unknown` rustc target stdlib is installed.
pub fn has_wasm32_target() -> bool {
	let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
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
	fs::read_dir(&libdir).is_ok_and(|mut entries| {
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

fn workspace_root() -> Result<PathBuf> {
	Path::new(env!("CARGO_MANIFEST_DIR"))
		.parent()
		.and_then(Path::parent)
		.map(Path::to_path_buf)
		.ok_or_else(|| {
			check_failed(
				"cannot locate workspace root from CARGO_MANIFEST_DIR",
				"pass `--wasm FILE` pointing at a compiled wasm_repro.wasm",
			)
		})
}

fn parse_artifact_path(stdout: &[u8]) -> Option<PathBuf> {
	let text = std::str::from_utf8(stdout).ok()?;

	for line in text.lines() {
		let Ok(value) = serde_json::from_str::<Value>(line) else {
			continue;
		};

		if value["reason"] == "compiler-artifact"
			&& value["target"]["name"] == "wasm_repro"
			&& let Some(path) = value["executable"].as_str()
		{
			return Some(PathBuf::from(path));
		}
	}

	None
}

fn build_wasm_probe() -> Result<Vec<u8>> {
	if !has_wasm32_target() {
		return Err(check_failed(
			"rustc target `wasm32-unknown-unknown` is not installed",
			"run `rustup target add wasm32-unknown-unknown`, or pass `--wasm FILE`",
		));
	}

	let root = workspace_root()?;
	let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
	let output = Command::new(&cargo)
		.current_dir(&root)
		.args([
			"build",
			"--locked",
			"--release",
			"--target",
			"wasm32-unknown-unknown",
			"-p",
			"leptoskit_model_tool",
			"--example",
			"wasm_repro",
			"--no-default-features",
			"--message-format=json-render-diagnostics",
		])
		.output()
		.map_err(|error| Failure::io("start cargo for wasm32 build", Path::new("cargo"), &error))?;

	if !output.status.success() {
		return Err(check_failed(
			format!(
				"building wasm32 probe failed: {}",
				String::from_utf8_lossy(&output.stderr).trim()
			),
			"fix the wasm32 build errors reported above",
		));
	}

	let artifact = parse_artifact_path(&output.stdout).ok_or_else(|| {
		check_failed(
			"cargo built wasm_repro without reporting an artifact path",
			"pass `--wasm FILE` pointing at wasm_repro.wasm",
		)
	})?;
	fs::read(&artifact).map_err(|error| Failure::io("read", &artifact, &error))
}

/// Loads `override_path` or `LEPTOSKIT_MODEL_WASM_REPRO`, or compiles `wasm_repro`
/// once for `wasm32-unknown-unknown` and caches its bytes in memory.
pub fn load_wasm_probe(override_path: Option<&Path>) -> Result<Vec<u8>> {
	if let Some(path) = override_path {
		return fs::read(path).map_err(|error| Failure::io("read", path, &error));
	}

	if let Ok(path) = env::var(WASM_ENV)
		&& !path.is_empty()
	{
		let path = PathBuf::from(path);
		return fs::read(&path).map_err(|error| Failure::io("read", &path, &error));
	}

	let mut guard = cache().lock().map_err(|_| {
		check_failed(
			"wasm probe cache lock poisoned",
			"rerun the command in a fresh process",
		)
	})?;

	if let Some(bytes) = guard.as_ref() {
		return Ok(bytes.clone());
	}

	let bytes = build_wasm_probe()?;
	*guard = Some(bytes.clone());
	Ok(bytes)
}

fn wasm_engine() -> Result<Engine> {
	let mut config = Config::new();
	config.cranelift_nan_canonicalization(true);
	Engine::new(&config).map_err(|error| {
		check_failed(
			format!("wasmtime engine failed: {error:#}"),
			"check Wasmtime runtime support on this host",
		)
	})
}

fn wasm_linker(engine: &Engine) -> Result<Linker<GuestState>> {
	let mut linker: Linker<GuestState> = Linker::new(engine);
	linker
		.func_wrap(
			"env",
			"host_emit",
			|mut caller: Caller<'_, GuestState>, ptr: i32, len: i32| -> wasmtime::Result<()> {
				let Some(wasmtime::Extern::Memory(memory)) = caller.get_export("memory") else {
					wasmtime::bail!("wasm module does not export linear memory");
				};
				let start = usize::try_from(ptr).map_err(|_| wasmtime::format_err!("bad ptr"))?;
				let count = usize::try_from(len).map_err(|_| wasmtime::format_err!("bad len"))?;
				let mut bytes = vec![0_u8; count];
				memory.read(&caller, start, &mut bytes)?;
				caller.data_mut().output = bytes;
				Ok(())
			},
		)
		.map_err(|error| {
			check_failed(
				format!("linking host_emit failed: {error:#}"),
				"report this bug in leptoskit_model_tool",
			)
		})?;
	Ok(linker)
}

/// Executes `wasm_bytes` inside Wasmtime and returns the decoded report with peak memory
/// and compile/run timings.
pub fn run_wasm(wasm_bytes: &[u8]) -> Result<WasmRun> {
	let engine = wasm_engine()?;
	let compile_start = Instant::now();
	let module = Module::new(&engine, wasm_bytes).map_err(|error| {
		check_failed(
			format!("wasmtime failed to compile wasm module: {error:#}"),
			"rebuild the wasm32-unknown-unknown probe",
		)
	})?;
	let compile_ms = compile_start.elapsed().as_secs_f64() * 1000.;
	let linker = wasm_linker(&engine)?;

	let mut store = Store::new(
		&engine,
		GuestState {
			output: Vec::new(),
			limiter: MemoryTracker { peak_bytes: 0 },
		},
	);
	store.limiter(|state| &mut state.limiter);
	let instance = linker.instantiate(&mut store, &module).map_err(|error| {
		check_failed(
			format!("wasmtime failed to instantiate module: {error:#}"),
			"check the wasm32 probe imports",
		)
	})?;
	let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| {
		check_failed(
			"wasm module does not export `memory`",
			"rebuild the wasm_repro example",
		)
	})?;
	let initial_memory_bytes = memory.data_size(&store);
	let entry = instance
		.get_typed_func::<(), i32>(&mut store, "repro_run")
		.map_err(|error| {
			check_failed(
				format!("wasm module is missing `repro_run`: {error:#}"),
				"rebuild the wasm_repro example",
			)
		})?;

	let run_start = Instant::now();
	let status = entry.call(&mut store, ()).map_err(|error| {
		check_failed(
			format!("wasm32 execution trapped: {error:#}"),
			"inspect the portable kernel for host-only calls",
		)
	})?;
	let run_ms = run_start.elapsed().as_secs_f64() * 1000.;
	let final_memory_bytes = memory.data_size(&store);

	if status != 0 {
		return Err(check_failed(
			format!("wasm32 probe returned error status {status}"),
			"inspect `repro::evaluate_suite` for the failing fixture",
		));
	}

	let state = store.into_data();
	let peak_memory_bytes = state
		.limiter
		.peak_bytes
		.max(initial_memory_bytes)
		.max(final_memory_bytes);
	let report: SuiteReport = serde_json::from_slice(&state.output).map_err(|error| {
		check_failed(
			format!("cannot decode wasm32 report JSON: {error}"),
			"verify the wasm32 probe matches this version of the tool",
		)
	})?;

	Ok(WasmRun {
		report,
		module_bytes: wasm_bytes.len(),
		compile_ms,
		run_ms,
		initial_memory_bytes,
		peak_memory_bytes,
	})
}

/// Evaluates the full fixture suite on dedicated Rayon pools of each thread count and
/// rejects any drift between thread counts.
pub fn run_thread_sweep(counts: &[usize]) -> Result<(SuiteReport, Vec<ThreadTiming>)> {
	let mut baseline: Option<SuiteReport> = None;
	let mut timings = Vec::with_capacity(counts.len());

	for &threads in counts {
		let pool = rayon::ThreadPoolBuilder::new()
			.num_threads(threads)
			.build()
			.map_err(|error| {
				check_failed(
					format!("failed to create {threads}-thread pool: {error}"),
					"retry with fewer threads",
				)
			})?;
		let start = Instant::now();
		let report = pool.install(evaluate_suite).map_err(|error| {
			check_failed(
				format!("native evaluation failed on {threads} thread(s): {error:#}"),
				"fix the failing geometry or texture stage",
			)
		})?;
		let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
		timings.push(ThreadTiming {
			threads,
			elapsed_ms,
		});

		if let Some(reference) = &baseline {
			compare_reports(reference, &report, &format!("threads={threads}")).map_err(
				|diags| {
					check_failed(
						format!(
							"thread-count drift detected on {threads} threads ({} mismatch(es))",
							diags.len()
						),
						"remove order-dependent reductions across parallel workers",
					)
					.measured(json!(diags))
				},
			)?;
		} else {
			baseline = Some(report);
		}
	}

	let report = baseline.ok_or_else(|| {
		check_failed(
			"no thread counts were evaluated",
			"pass at least one thread count",
		)
	})?;
	Ok((report, timings))
}

/// Runs the complete Slice 2 reproducibility check and returns its JSON report.
pub fn command(wasm_path: Option<&Path>) -> Result<Value> {
	let load_before = load_average();
	let (native, thread_timings) = run_thread_sweep(&THREAD_COUNTS)?;
	let native_peak_rss_kib = peak_rss_kib();
	verify_pins(&native).map_err(|diags| {
		check_failed(
			format!("{} pinned digest(s) drifted on native host", diags.len()),
			"renew pins in src/pins.rs only if the byte change is intentional",
		)
		.measured(json!(diags))
	})?;

	let wasm_bytes = load_wasm_probe(wasm_path)?;
	let wasm = run_wasm(&wasm_bytes)?;
	verify_pins(&wasm.report).map_err(|diags| {
		check_failed(
			format!("{} pinned digest(s) drifted on wasm32", diags.len()),
			"isolate the first divergent stage between native and wasm32",
		)
		.measured(json!(diags))
	})?;
	compare_reports(&native, &wasm.report, "wasm32-unknown-unknown").map_err(|diags| {
		check_failed(
			format!(
				"native vs wasm32 divergence detected ({} mismatch(es))",
				diags.len()
			),
			"replace divergent math or ordering in the portable kernel",
		)
		.measured(json!(diags))
	})?;

	Ok(json!({
		"pinsMatch": true,
		"threadsMatch": true,
		"wasmMatch": true,
		"host": {
			"system": format!("{} {}", env::consts::OS, env::consts::ARCH),
			"os": env::consts::OS,
			"arch": env::consts::ARCH,
			"logicalCores": std::thread::available_parallelism().map_or(0, usize::from),
			"profile": if cfg!(debug_assertions) { "debug" } else { "release" },
			"loadAverage": { "before": load_before, "after": load_average() },
		},
		"native": {
			"threadTimings": thread_timings,
			"peakRssKiB": native_peak_rss_kib,
		},
		"wasm32": {
			"target": "wasm32-unknown-unknown",
			"runtime": "wasmtime",
			"moduleBytes": wasm.module_bytes,
			"compileMs": wasm.compile_ms,
			"runMs": wasm.run_ms,
			"initialMemoryBytes": wasm.initial_memory_bytes,
			"peakMemoryBytes": wasm.peak_memory_bytes,
			"peakMemoryKiB": wasm.peak_memory_bytes.div_ceil(1024),
			"hostProcessPeakRssKiB": peak_rss_kib(),
		},
		"report": native,
	}))
}
