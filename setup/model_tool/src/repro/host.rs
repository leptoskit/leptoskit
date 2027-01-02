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
	env, fmt, fs,
	path::{Path, PathBuf},
	process::Command,
	sync::{Arc, Condvar, Mutex, OnceLock},
	thread::{self, JoinHandle},
	time::{Duration, Instant},
};
use wasmtime::{Caller, Config, Engine, Linker, Module, ResourceLimiter, Store, Trap};

/// Environment variable pointing to a pre-built `wasm_repro.wasm` binary.
pub const WASM_ENV: &str = "LEPTOSKIT_MODEL_WASM_REPRO";
/// Thread counts verified for zero-drift host parallelism.
pub const THREAD_COUNTS: [usize; 3] = [1, 2, 4];
/// Maximum Wasmtime fuel consumed by a single guest run (~16x headroom over the
/// measured `wasm_repro.wasm` run of ~3.73B fuel).
pub const MAX_WASM_FUEL: u64 = 60_000_000_000;
/// Wall-clock deadline enforced by Wasmtime epoch interruption as defense-in-depth.
pub const WASM_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum single or cumulative payload accepted from `env.host_emit` (16 MiB).
pub const MAX_EMIT_BYTES: usize = 16 * 1024 * 1024;
/// Maximum linear memory size permitted for a Wasm32 guest (256 MiB).
pub const MAX_WASM_MEMORY_BYTES: usize = 256 * 1024 * 1024;
/// Maximum element count permitted for any Wasm32 guest table.
pub const MAX_WASM_TABLE_ELEMENTS: usize = 65_536;
/// Maximum linear memories permitted per guest store.
pub const MAX_WASM_MEMORIES: usize = 1;
/// Maximum tables permitted per guest store.
pub const MAX_WASM_TABLES: usize = 4;
/// Maximum instances permitted per guest store.
pub const MAX_WASM_INSTANCES: usize = 1;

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
	pub fuel_consumed: u64,
}

struct GuestState {
	output: Vec<u8>,
	total_emitted_bytes: usize,
	limiter: MemoryTracker,
}

#[derive(Clone, Copy, Debug)]
enum HostLimitError {
	MemoryBytes {
		desired: Option<usize>,
		limit: usize,
	},
	TableElements {
		desired: Option<usize>,
		limit: usize,
	},
	EmitBytes {
		requested: usize,
		limit: usize,
	},
	EmitOutOfBounds {
		start: usize,
		len: usize,
		memory_bytes: usize,
	},
}

impl fmt::Display for HostLimitError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match *self {
			Self::MemoryBytes {
				desired: Some(n),
				limit,
			} => {
				write!(
					f,
					"wasm32 linear memory growth to {n} bytes exceeds ceiling ({limit} bytes)"
				)
			}
			Self::MemoryBytes {
				desired: None,
				limit,
			} => {
				write!(
					f,
					"wasm32 linear memory growth failed or overflowed ceiling ({limit} bytes)"
				)
			}
			Self::TableElements {
				desired: Some(n),
				limit,
			} => {
				write!(
					f,
					"wasm32 table growth to {n} elements exceeds ceiling ({limit} elements)"
				)
			}
			Self::TableElements {
				desired: None,
				limit,
			} => {
				write!(
					f,
					"wasm32 table growth failed or overflowed ceiling ({limit} elements)"
				)
			}
			Self::EmitBytes { requested, limit } => {
				write!(
					f,
					"wasm32 host_emit payload of {requested} bytes exceeds ceiling ({limit} bytes)"
				)
			}
			Self::EmitOutOfBounds {
				start,
				len,
				memory_bytes,
			} => write!(
				f,
				"wasm32 host_emit slice [{start}..+{len}] exceeds linear memory ({memory_bytes} bytes)"
			),
		}
	}
}

impl std::error::Error for HostLimitError {}

struct MemoryTracker {
	peak_bytes: usize,
	max_memory_bytes: usize,
	max_table_elements: usize,
}

impl ResourceLimiter for MemoryTracker {
	fn memory_growing(
		&mut self,
		current: usize,
		desired: usize,
		maximum: Option<usize>,
	) -> wasmtime::Result<bool> {
		self.peak_bytes = self.peak_bytes.max(current);

		if desired > self.max_memory_bytes {
			return Err(wasmtime::Error::new(HostLimitError::MemoryBytes {
				desired: Some(desired),
				limit: self.max_memory_bytes,
			}));
		}

		if maximum.is_some_and(|limit| desired > limit) {
			return Ok(false);
		}

		self.peak_bytes = self.peak_bytes.max(desired);

		Ok(true)
	}

	fn memory_grow_failed(&mut self, _error: wasmtime::Error) -> wasmtime::Result<()> {
		Err(wasmtime::Error::new(HostLimitError::MemoryBytes {
			desired: None,
			limit: self.max_memory_bytes,
		}))
	}

	fn table_growing(
		&mut self,
		_current: usize,
		desired: usize,
		maximum: Option<usize>,
	) -> wasmtime::Result<bool> {
		if desired > self.max_table_elements {
			return Err(wasmtime::Error::new(HostLimitError::TableElements {
				desired: Some(desired),
				limit: self.max_table_elements,
			}));
		}

		Ok(maximum.is_none_or(|limit| desired <= limit))
	}

	fn table_grow_failed(&mut self, _error: wasmtime::Error) -> wasmtime::Result<()> {
		Err(wasmtime::Error::new(HostLimitError::TableElements {
			desired: None,
			limit: self.max_table_elements,
		}))
	}

	fn instances(&self) -> usize {
		MAX_WASM_INSTANCES
	}

	fn tables(&self) -> usize {
		MAX_WASM_TABLES
	}

	fn memories(&self) -> usize {
		MAX_WASM_MEMORIES
	}
}

struct EpochWatchdog {
	signal: Arc<(Mutex<bool>, Condvar)>,
	handle: Option<JoinHandle<()>>,
}

impl EpochWatchdog {
	fn start(engine: Engine, timeout: Duration) -> Result<Self> {
		let signal = Arc::new((Mutex::new(false), Condvar::new()));
		let worker_signal = Arc::clone(&signal);
		let handle = thread::Builder::new()
			.name("wasm-epoch-watchdog".to_owned())
			.spawn(move || {
				let (lock, cvar) = &*worker_signal;
				let Ok(guard) = lock.lock() else {
					return;
				};
				let Ok((stopped, _)) = cvar.wait_timeout_while(guard, timeout, |done| !*done)
				else {
					return;
				};

				if !*stopped {
					engine.increment_epoch();
				}
			})
			.map_err(|error| {
				check_failed(
					format!("failed to start wasm epoch watchdog thread: {error}"),
					"retry when OS threads are available",
				)
			})?;
		Ok(Self {
			signal,
			handle: Some(handle),
		})
	}
}

impl Drop for EpochWatchdog {
	fn drop(&mut self) {
		let (lock, cvar) = &*self.signal;

		if let Ok(mut stopped) = lock.lock() {
			*stopped = true;
			cvar.notify_one();
		}

		if let Some(handle) = self.handle.take() {
			let _ = handle.join();
		}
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
	config.consume_fuel(true);
	config.epoch_interruption(true);
	Engine::new(&config).map_err(|error| {
		check_failed(
			format!("wasmtime engine failed: {error:#}"),
			"check Wasmtime runtime support on this host",
		)
	})
}

fn handle_host_emit(
	mut caller: Caller<'_, GuestState>,
	ptr: u32,
	len: u32,
) -> wasmtime::Result<()> {
	let start = usize::try_from(ptr)
		.map_err(|_| wasmtime::format_err!("host_emit pointer does not fit in usize"))?;
	let count = usize::try_from(len)
		.map_err(|_| wasmtime::format_err!("host_emit length does not fit in usize"))?;
	let total = caller
		.data()
		.total_emitted_bytes
		.checked_add(count)
		.ok_or_else(|| {
			wasmtime::Error::new(HostLimitError::EmitBytes {
				requested: usize::MAX,
				limit: MAX_EMIT_BYTES,
			})
		})?;

	if count > MAX_EMIT_BYTES || total > MAX_EMIT_BYTES {
		return Err(wasmtime::Error::new(HostLimitError::EmitBytes {
			requested: total.max(count),
			limit: MAX_EMIT_BYTES,
		}));
	}

	let Some(wasmtime::Extern::Memory(memory)) = caller.get_export("memory") else {
		wasmtime::bail!("wasm module does not export linear memory");
	};
	let memory_bytes = memory.data_size(&caller);
	let oob = || HostLimitError::EmitOutOfBounds {
		start,
		len: count,
		memory_bytes,
	};
	let end = start
		.checked_add(count)
		.filter(|&end| end <= memory_bytes)
		.ok_or_else(|| wasmtime::Error::new(oob()))?;
	let slice = memory
		.data(&caller)
		.get(start..end)
		.ok_or_else(|| wasmtime::Error::new(oob()))?;
	let bytes = slice.to_vec();
	let state = caller.data_mut();
	state.total_emitted_bytes = total;
	state.output = bytes;

	Ok(())
}

fn wasm_linker(engine: &Engine) -> Result<Linker<GuestState>> {
	let mut linker: Linker<GuestState> = Linker::new(engine);
	linker
		.func_wrap("env", "host_emit", handle_host_emit)
		.map_err(|error| {
			check_failed(
				format!("linking host_emit failed: {error:#}"),
				"report this bug in leptoskit_model_tool",
			)
		})?;

	Ok(linker)
}

fn limit_exceeded(message: String, next: &str, measured: Option<usize>, limit: usize) -> Failure {
	let failure = Failure::new(Code::LimitExceeded, message, next).allowed(json!([0, limit]));

	if let Some(value) = measured {
		failure.measured(value)
	} else {
		failure
	}
}

fn limit_failure(limit_error: HostLimitError) -> Failure {
	let message = limit_error.to_string();

	match limit_error {
		HostLimitError::MemoryBytes { desired, limit } => limit_exceeded(
			message,
			"keep guest linear memory within the host ceiling",
			desired,
			limit,
		),
		HostLimitError::TableElements { desired, limit } => limit_exceeded(
			message,
			"keep guest table growth within the host ceiling",
			desired,
			limit,
		),
		HostLimitError::EmitBytes { requested, limit } => limit_exceeded(
			message,
			"keep host_emit output within the payload ceiling",
			Some(requested),
			limit,
		),
		HostLimitError::EmitOutOfBounds {
			start,
			len,
			memory_bytes,
		} => check_failed(
			message,
			"pass an in-bounds linear memory slice to host_emit",
		)
		.measured(json!({ "start": start, "len": len }))
		.allowed(json!([0, memory_bytes])),
	}
}

#[derive(Clone, Copy)]
struct ExecutionLimits {
	fuel: u64,
	timeout: Duration,
}

fn classify_wasm_error(
	phase: &str,
	error: &wasmtime::Error,
	limits: ExecutionLimits,
	next: &str,
) -> Failure {
	if let Some(&limit_error) = error.downcast_ref::<HostLimitError>() {
		return limit_failure(limit_error);
	}

	match error.downcast_ref::<Trap>() {
		Some(Trap::OutOfFuel) => Failure::new(
			Code::LimitExceeded,
			format!("wasm32 {phase} exceeded fuel budget ({})", limits.fuel),
			"inspect the wasm module for infinite loops or unbounded work",
		)
		.measured(limits.fuel)
		.allowed(json!([0, limits.fuel])),
		Some(Trap::Interrupt) => {
			let limit_ms = u64::try_from(limits.timeout.as_millis()).unwrap_or(u64::MAX);
			Failure::new(
				Code::LimitExceeded,
				format!("wasm32 {phase} exceeded wall-clock deadline ({limit_ms} ms)"),
				"inspect the wasm module for non-terminating execution",
			)
			.measured(limit_ms)
			.allowed(json!([0, limit_ms]))
		}
		_ => check_failed(format!("wasm32 {phase} failed: {error:#}"), next),
	}
}

fn configure_store(engine: &Engine, fuel_limit: u64) -> Result<Store<GuestState>> {
	let mut store = Store::new(
		engine,
		GuestState {
			output: Vec::new(),
			total_emitted_bytes: 0,
			limiter: MemoryTracker {
				peak_bytes: 0,
				max_memory_bytes: MAX_WASM_MEMORY_BYTES,
				max_table_elements: MAX_WASM_TABLE_ELEMENTS,
			},
		},
	);
	store.limiter(|state| &mut state.limiter);
	store.set_fuel(fuel_limit).map_err(|error| {
		check_failed(
			format!("failed to configure wasmtime fuel budget: {error:#}"),
			"report this bug in leptoskit_model_tool",
		)
	})?;
	store.set_epoch_deadline(1);
	store.epoch_deadline_trap();

	Ok(store)
}

struct ProbeOutcome {
	run_ms: f64,
	initial_memory_bytes: usize,
	final_memory_bytes: usize,
}

fn execute_wasm_probe(
	linker: &Linker<GuestState>,
	module: &Module,
	store: &mut Store<GuestState>,
	limits: ExecutionLimits,
) -> Result<ProbeOutcome> {
	let watchdog = EpochWatchdog::start(store.engine().clone(), limits.timeout)?;
	let instance = linker.instantiate(&mut *store, module).map_err(|error| {
		classify_wasm_error(
			"instantiation",
			&error,
			limits,
			"check the wasm32 probe imports and resource usage",
		)
	})?;
	let memory = instance.get_memory(&mut *store, "memory").ok_or_else(|| {
		check_failed(
			"wasm module does not export `memory`",
			"rebuild the wasm_repro example",
		)
	})?;
	let initial_memory_bytes = memory.data_size(&*store);
	let entry = instance
		.get_typed_func::<(), i32>(&mut *store, "repro_run")
		.map_err(|error| {
			check_failed(
				format!("wasm module is missing `repro_run`: {error:#}"),
				"rebuild the wasm_repro example",
			)
		})?;

	let run_start = Instant::now();
	let status = entry.call(&mut *store, ()).map_err(|error| {
		classify_wasm_error(
			"execution",
			&error,
			limits,
			"inspect the portable kernel for host-only calls",
		)
	})?;
	let run_ms = run_start.elapsed().as_secs_f64() * 1000.;
	drop(watchdog);

	if status != 0 {
		return Err(check_failed(
			format!("wasm32 probe returned error status {status}"),
			"inspect `repro::evaluate_suite` for the failing fixture",
		));
	}

	let final_memory_bytes = memory.data_size(&*store);

	Ok(ProbeOutcome {
		run_ms,
		initial_memory_bytes,
		final_memory_bytes,
	})
}

/// Executes `wasm_bytes` inside Wasmtime under default fuel, timeout, memory, table,
/// and `host_emit` ceilings, returning the decoded report with peak memory and timings.
pub fn run_wasm(wasm_bytes: &[u8]) -> Result<WasmRun> {
	run_wasm_with_limits(wasm_bytes, MAX_WASM_FUEL, WASM_TIMEOUT)
}

pub(crate) fn run_wasm_with_limits(
	wasm_bytes: &[u8],
	fuel_limit: u64,
	timeout: Duration,
) -> Result<WasmRun> {
	let limits = ExecutionLimits {
		fuel: fuel_limit,
		timeout,
	};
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
	let mut store = configure_store(&engine, limits.fuel)?;

	let outcome = execute_wasm_probe(&linker, &module, &mut store, limits)?;
	let fuel_consumed = limits.fuel.saturating_sub(store.get_fuel().unwrap_or(0));
	let state = store.into_data();
	let peak_memory_bytes = state
		.limiter
		.peak_bytes
		.max(outcome.initial_memory_bytes)
		.max(outcome.final_memory_bytes);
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
		run_ms: outcome.run_ms,
		initial_memory_bytes: outcome.initial_memory_bytes,
		peak_memory_bytes,
		fuel_consumed,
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
			"logicalCores": thread::available_parallelism().map_or(0, usize::from),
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
			"fuelConsumed": wasm.fuel_consumed,
			"fuelLimit": MAX_WASM_FUEL,
			"initialMemoryBytes": wasm.initial_memory_bytes,
			"peakMemoryBytes": wasm.peak_memory_bytes,
			"peakMemoryKiB": wasm.peak_memory_bytes.div_ceil(1024),
			"memoryLimitBytes": MAX_WASM_MEMORY_BYTES,
			"hostProcessPeakRssKiB": peak_rss_kib(),
		},
		"report": native,
	}))
}
