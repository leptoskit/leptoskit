//! The engines that run a guest.
//!
//! With the `interpreted` feature (enabled by default), every guest can run on
//! the `wasmi` interpreter, which needs no executable memory and so runs
//! everywhere, including iOS and guests fetched by code push. With the
//! `compiled` feature, a guest compiled to machine code when the app was built
//! runs on Wasmtime instead, with the same imports, limits, and fuel; see
//! [`crate::WasmHost::from_precompiled`].
//!
//! Both engines build their guest from the same source, `engine/guest.rs`,
//! so the two cannot drift apart: each engine module names its runtime `rt`
//! and supplies only what its API spells differently.

use crate::HostState;
use crate::WasmError;

#[cfg(not(any(feature = "interpreted", feature = "compiled")))]
compile_error!("leptoskit_wasm requires at least one of the `interpreted` or `compiled` features");

#[cfg(feature = "compiled")]
mod compiled;
#[cfg(feature = "interpreted")]
mod interpreted;

#[cfg(feature = "precompile")]
pub(crate) use compiled::precompile;

/// When the interpreter checks a guest's function bodies. Wasmtime checks
/// a module whole when it compiles it, before the app is built.
#[derive(Clone, Copy)]
#[cfg_attr(not(feature = "interpreted"), allow(dead_code))]
pub(crate) enum Validation {
	/// Each function when it is first called. Starting an app then skips
	/// checking the many functions its first frames never run, which was
	/// most of the cost of loading a guest. A body that is not valid traps
	/// when called instead of failing the load; at launch there is no
	/// earlier guest to keep either way.
	OnFirstCall,
	/// Every function before the module loads, so a replacement that would
	/// fail later is refused while the running guest keeps working.
	UpFront,
}

/// One guest, and the engine that runs it.
#[allow(
	clippy::large_enum_variant,
	reason = "a host holds one, for as long as it runs"
)]
pub(crate) enum Runtime {
	/// Interpreted by wasmi.
	#[cfg(feature = "interpreted")]
	Interpreted(interpreted::Guest),
	/// Compiled to machine code before it reached the device, run by Wasmtime.
	#[cfg(feature = "compiled")]
	Compiled(compiled::Guest),
}

/// Calls the same method on whichever engine's guest this is.
macro_rules! dispatch {
	($runtime:expr, $guest:ident => $body:expr) => {
		match $runtime {
			#[cfg(feature = "interpreted")]
			Runtime::Interpreted($guest) => $body,
			#[cfg(feature = "compiled")]
			Runtime::Compiled($guest) => $body,
		}
	};
}

impl Runtime {
	/// Instantiates a wasm module on the interpreter.
	///
	/// With the `precompile` feature, `LEPTOSKIT_WASM_ENGINE=compiled` compiles
	/// it for Wasmtime instead, so a test suite can run every guest on both
	/// engines.
	pub(crate) fn load(wasm: &[u8], validation: Validation) -> Result<Self, WasmError> {
		Self::load_with_features(wasm, validation, leptoskit_native::wire::READ_FEATURES)
	}

	pub(crate) fn load_with_features(
		wasm: &[u8],
		validation: Validation,
		wire_features: u64,
	) -> Result<Self, WasmError> {
		#[cfg(feature = "precompile")]
		if std::env::var_os("LEPTOSKIT_WASM_ENGINE").is_some_and(|engine| engine == "compiled") {
			return compiled::Guest::compile_with_features(wasm, wire_features).map(Self::Compiled);
		}

		#[cfg(feature = "interpreted")]
		{
			interpreted::Guest::load_with_features(wasm, validation, wire_features)
				.map(Self::Interpreted)
		}

		#[cfg(not(feature = "interpreted"))]
		{
			let _ = (wasm, validation, wire_features);
			Err(WasmError::Compile(
				"the wasm interpreter (`interpreted` feature) is disabled in this build; load a \
				 precompiled guest package instead"
					.to_owned(),
			))
		}
	}

	/// Loads a guest that [`precompile`] compiled for this build.
	///
	/// # Safety
	///
	/// `bytes` must be what [`precompile`] produced; see
	/// [`crate::WasmHost::from_precompiled`].
	#[cfg(feature = "compiled")]
	#[allow(unsafe_code)]
	pub(crate) unsafe fn load_precompiled(bytes: &[u8]) -> Result<Self, WasmError> {
		// SAFETY: the caller upholds the contract above.
		unsafe { compiled::Guest::load(bytes) }.map(Self::Compiled)
	}

	/// Which engine runs the guest.
	pub(crate) fn engine(&self) -> crate::Engine {
		match self {
			#[cfg(feature = "interpreted")]
			Self::Interpreted(_) => crate::Engine::Interpreted,
			#[cfg(feature = "compiled")]
			Self::Compiled(_) => crate::Engine::Compiled,
		}
	}

	pub(crate) fn state(&self) -> &HostState {
		dispatch!(self, guest => guest.state())
	}

	pub(crate) fn state_mut(&mut self) -> &mut HostState {
		dispatch!(self, guest => guest.state_mut())
	}

	pub(crate) fn has_viewport(&self) -> bool {
		dispatch!(self, guest => guest.has_viewport())
	}

	pub(crate) fn viewport(&mut self, width: f32, height: f32) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.viewport(width, height))
	}

	pub(crate) fn has_plugins_ready(&self) -> bool {
		dispatch!(self, guest => guest.has_plugins_ready())
	}

	pub(crate) fn check_plugins_ready(&self) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.check_plugins_ready())
	}

	pub(crate) fn plugins_ready(&mut self) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.plugins_ready())
	}

	pub(crate) fn poll(&mut self) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.poll())
	}

	pub(crate) fn has_system_back(&self) -> bool {
		dispatch!(self, guest => guest.has_system_back())
	}

	pub(crate) fn system_back(&mut self) -> Result<i32, WasmError> {
		dispatch!(self, guest => guest.system_back())
	}

	pub(crate) fn flush(&mut self) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.flush())
	}

	pub(crate) fn fuel_left(&self) -> u64 {
		dispatch!(self, guest => guest.fuel_left())
	}

	pub(crate) fn set_fuel(&mut self, fuel: u64) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.set_fuel(fuel))
	}

	pub(crate) fn main(&mut self) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.main())
	}

	pub(crate) fn event(
		&mut self,
		wire_id: i64,
		code: i32,
		ptr: i32,
		len: i32,
	) -> Result<i32, WasmError> {
		dispatch!(self, guest => guest.event(wire_id, code, ptr, len))
	}

	pub(crate) fn has_clock(&self) -> bool {
		dispatch!(self, guest => guest.has_clock())
	}

	pub(crate) fn clock(&mut self, ms: i64) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.clock(ms))
	}

	pub(crate) fn read_panic_info(&mut self) -> Option<Vec<u8>> {
		dispatch!(self, guest => guest.read_panic_info())
	}

	pub(crate) fn has_alloc(&self) -> bool {
		dispatch!(self, guest => guest.has_alloc())
	}

	pub(crate) fn alloc(&mut self, len: u32) -> Result<Option<u32>, WasmError> {
		dispatch!(self, guest => guest.alloc(len))
	}

	pub(crate) fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), WasmError> {
		dispatch!(self, guest => guest.write(ptr, bytes))
	}
}
