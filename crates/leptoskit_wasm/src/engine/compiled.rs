//! Wasmtime, for a guest compiled to machine code before it reached the
//! device.
//!
//! The app carries only Wasmtime's runtime; the compiler runs where the app
//! is built (the `precompile` feature). A platform that forbids executable
//! memory, such as iOS, and a guest fetched by code push stay on the
//! interpreter.

pub(crate) use wasmtime as rt;
use wasmtime::ResourceLimiter;

use crate::Fault;
use crate::HostTrap;
use crate::WasmError;
use crate::resource_limits::ResourceLimits;

#[allow(
	clippy::duplicate_mod,
	reason = "each engine builds the shared guest code against its own runtime"
)]
#[path = "guest.rs"]
mod guest;

pub(crate) use guest::Guest;

/// Whether `target` disables signal-based traps and large virtual-memory guard
/// reservations: Android's runtime installs its own fault handlers, and iOS
/// forbids guard-page / Mach-signal trap tricks for static AOT code.
#[cfg(feature = "precompile")]
fn uses_explicit_bounds(target: &str) -> bool {
	target.contains("android") || target.contains("ios")
}

/// The settings a guest is compiled with and loaded under. A precompiled guest
/// loads only into an engine with the same settings, so both sides build theirs
/// here.
fn config(explicit_bounds: bool) -> rt::Config {
	let mut config = rt::Config::new();
	config.consume_fuel(true);
	// A trap is an error the host reports, not something to debug in place:
	// skip capturing the guest's stack for it.
	config.wasm_backtrace_max_frames(None);

	if explicit_bounds {
		// Android's runtime installs its own fault handlers and iOS disallows
		// large virtual-memory guard reservations / signal-based trap handling,
		// so bounds are checked explicitly instead.
		config.signals_based_traps(false);
		config.memory_reservation(0);
		config.memory_guard_size(0);
	}

	config
}

fn engine(config: &rt::Config) -> Result<rt::Engine, WasmError> {
	rt::Engine::new(config).map_err(|error| WasmError::Compile(format!("{error:#}")))
}

/// The engine that loads and runs guests on this machine, cached across
/// guest loads so repeated instantiations skip engine setup.
fn local_engine() -> Result<&'static rt::Engine, WasmError> {
	static ENGINE: std::sync::OnceLock<Result<rt::Engine, String>> = std::sync::OnceLock::new();
	ENGINE
		.get_or_init(|| {
			engine(&config(cfg!(any(target_os = "android", target_os = "ios"))))
				.map_err(|error| error.to_string())
		})
		.as_ref()
		.map_err(|message| WasmError::Compile(message.clone()))
}

impl Guest {
	/// Loads a guest [`precompile`] compiled.
	///
	/// # Safety
	///
	/// `bytes` must be what [`precompile`] produced; see
	/// [`crate::WasmHost::from_precompiled`].
	#[allow(unsafe_code)]
	pub(crate) unsafe fn load(bytes: &[u8]) -> Result<Self, WasmError> {
		let engine = local_engine()?;
		// SAFETY: the caller promises these bytes came from `precompile`.
		// Wasmtime still refuses ones compiled by another version, with other
		// settings, or for features this CPU lacks.
		let module = unsafe { rt::Module::deserialize(engine, bytes) }
			.map_err(|error| WasmError::Compile(format!("{error:#}")))?;
		Self::instantiate_with_features(engine, &module, leptoskit_native::wire::READ_FEATURES)
	}

	/// Compiles a wasm module for this machine, offering `wire_features`.
	#[cfg(feature = "precompile")]
	pub(crate) fn compile_with_features(
		wasm: &[u8],
		wire_features: u64,
	) -> Result<Self, WasmError> {
		let engine = local_engine()?;
		let module = rt::Module::new(engine, wasm)
			.map_err(|error| WasmError::Compile(format!("{error:#}")))?;
		Self::instantiate_with_features(engine, &module, wire_features)
	}
}

/// Compiles a wasm module to the machine code
/// [`crate::WasmHost::from_precompiled`] runs, for the Rust target triple
/// `target`.
#[cfg(feature = "precompile")]
pub(crate) fn precompile(wasm: &[u8], target: &str) -> Result<Vec<u8>, WasmError> {
	let mut config = config(uses_explicit_bounds(target));
	config
		.target(target)
		.map_err(|error| WasmError::Compile(format!("{error:#}")))?;
	engine(&config)?
		.precompile_module(wasm)
		.map_err(|error| WasmError::Compile(format!("{error:#}")))
}

/// What linking a host function can fail with.
type LinkError = rt::Error;

fn instantiate(
	linker: &rt::Linker<guest::StoreData>,
	store: &mut rt::Store<guest::StoreData>,
	module: &rt::Module,
) -> Result<rt::Instance, rt::Error> {
	linker.instantiate(store, module)
}

fn trap(trap: HostTrap) -> rt::Error {
	rt::Error::new(trap)
}

fn fault(fault: Fault) -> rt::Error {
	match fault {
		Fault::Trap(host) => trap(host),
		Fault::OutOfFuel => rt::Error::new(rt::Trap::OutOfFuel),
	}
}

#[allow(
	clippy::needless_pass_by_value,
	reason = "used as a `map_err` callback"
)]
fn link_error(error: LinkError) -> WasmError {
	WasmError::Trap(format!("{error:#}"))
}

/// A growth [`Limits`] refused.
#[derive(Debug, thiserror::Error)]
#[error("resource limiter denied allocation")]
struct Denied;

#[allow(
	clippy::needless_pass_by_value,
	reason = "used as a `map_err` callback"
)]
fn wasm_error(error: rt::Error) -> WasmError {
	if let Some(HostTrap(message)) = error.downcast_ref::<HostTrap>() {
		return WasmError::Trap(message.clone());
	}

	if matches!(error.downcast_ref::<rt::Trap>(), Some(rt::Trap::OutOfFuel)) {
		return WasmError::OutOfFuel;
	}

	let message = format!("{error:#}");

	// Wasmtime reports a refused count, such as a third table, only in words.
	if error.downcast_ref::<Denied>().is_some() || message.starts_with("resource limit exceeded") {
		return WasmError::ResourceLimitExceeded;
	}

	WasmError::Trap(message)
}

/// Whether a shim's import signature is `(i32) -> i32`.
fn i32_to_i32(function: &rt::FuncType) -> bool {
	let mut params = function.params();
	let mut results = function.results();

	params.len() == 1
		&& results.len() == 1
		&& matches!(params.next(), Some(rt::ValType::I32))
		&& matches!(results.next(), Some(rt::ValType::I32))
}

fn results(function: &rt::FuncType) -> Vec<rt::ValType> {
	function.results().collect()
}

fn zero(ty: &rt::ValType) -> rt::Val {
	// Only a non-nullable reference has no zero; no shim returns one.
	rt::Val::default_for_ty(ty).unwrap_or(rt::Val::I32(0))
}

/// [`ResourceLimits`], as Wasmtime's limiter.
#[derive(Debug)]
struct Limits;

impl ResourceLimiter for Limits {
	fn memory_growing(
		&mut self,
		_current: usize,
		desired: usize,
		_maximum: Option<usize>,
	) -> rt::Result<bool> {
		if !ResourceLimits::memory_allowed(desired) {
			return Err(rt::Error::new(Denied));
		}

		Ok(true)
	}

	fn table_growing(
		&mut self,
		_current: usize,
		desired: usize,
		_maximum: Option<usize>,
	) -> rt::Result<bool> {
		if !ResourceLimits::table_allowed(desired) {
			return Err(rt::Error::new(Denied));
		}

		Ok(true)
	}

	fn instances(&self) -> usize {
		ResourceLimits::INSTANCES
	}

	fn tables(&self) -> usize {
		ResourceLimits::TABLES
	}

	fn memories(&self) -> usize {
		ResourceLimits::MEMORIES
	}
}
