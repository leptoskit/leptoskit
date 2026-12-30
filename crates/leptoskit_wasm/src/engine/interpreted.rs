//! The interpreter, wasmi: runs any guest, on every platform, including
//! those that forbid executable memory and guests fetched by code push.

pub(crate) use wasmi as rt;
use wasmi::ResourceLimiter;
use wasmi::TrapCode;
use wasmi::errors::ErrorKind;
use wasmi::errors::InstantiationError;
use wasmi::errors::MemoryError;
use wasmi::errors::TableError;
use wasmi_core::LimiterError;

use crate::Fault;
use crate::HostTrap;
use crate::WasmError;
use crate::engine::Validation;
use crate::resource_limits::ResourceLimits;

#[allow(
	clippy::duplicate_mod,
	reason = "each engine builds the shared guest code against its own runtime"
)]
#[path = "guest.rs"]
mod guest;

use std::sync::OnceLock;

pub(crate) use guest::Guest;

fn shared_engine(validation: Validation) -> &'static rt::Engine {
	static LAZY: OnceLock<rt::Engine> = OnceLock::new();
	static UP_FRONT: OnceLock<rt::Engine> = OnceLock::new();

	match validation {
		Validation::OnFirstCall => LAZY.get_or_init(|| {
			let mut config = rt::Config::default();
			config.consume_fuel(true);
			config.compilation_mode(rt::CompilationMode::Lazy);
			rt::Engine::new(&config)
		}),
		Validation::UpFront => UP_FRONT.get_or_init(|| {
			let mut config = rt::Config::default();
			config.consume_fuel(true);
			config.compilation_mode(rt::CompilationMode::LazyTranslation);
			rt::Engine::new(&config)
		}),
	}
}

impl Guest {
	/// Compiles a wasm module for the interpreter, offering `wire_features`.
	pub(crate) fn load_with_features(
		wasm: &[u8],
		validation: Validation,
		wire_features: u64,
	) -> Result<Self, WasmError> {
		let engine = shared_engine(validation);
		let module =
			rt::Module::new(engine, wasm).map_err(|error| WasmError::Compile(error.to_string()))?;
		Self::instantiate_with_features(engine, &module, wire_features)
	}
}

/// What linking a host function can fail with.
type LinkError = rt::errors::LinkerError;

fn instantiate(
	linker: &rt::Linker<guest::StoreData>,
	store: &mut rt::Store<guest::StoreData>,
	module: &rt::Module,
) -> Result<rt::Instance, rt::Error> {
	linker.instantiate_and_start(store, module)
}

impl wasmi::errors::HostError for HostTrap {}

fn trap(trap: HostTrap) -> rt::Error {
	rt::Error::host(trap)
}

fn fault(fault: Fault) -> rt::Error {
	match fault {
		Fault::Trap(host) => trap(host),
		Fault::OutOfFuel => rt::Error::from(TrapCode::OutOfFuel),
	}
}

fn link_error(error: LinkError) -> WasmError {
	WasmError::from(error)
}

fn wasm_error(error: rt::Error) -> WasmError {
	WasmError::from(error)
}

impl From<wasmi::Error> for WasmError {
	fn from(error: wasmi::Error) -> Self {
		if error.as_trap_code() == Some(TrapCode::OutOfFuel) {
			return Self::OutOfFuel;
		}

		match error.kind() {
			ErrorKind::TrapCode(TrapCode::GrowthOperationLimited)
			| ErrorKind::Memory(MemoryError::ResourceLimiterDeniedAllocation)
			| ErrorKind::Table(TableError::ResourceLimiterDeniedAllocation)
			| ErrorKind::Instantiation(
				InstantiationError::TooManyInstances
				| InstantiationError::TooManyTables
				| InstantiationError::TooManyMemories
				| InstantiationError::FailedToInstantiateMemory(
					MemoryError::ResourceLimiterDeniedAllocation,
				)
				| InstantiationError::FailedToInstantiateTable(
					TableError::ResourceLimiterDeniedAllocation,
				),
			) => Self::ResourceLimitExceeded,
			_ => Self::Trap(error.to_string()),
		}
	}
}

impl From<wasmi::errors::LinkerError> for WasmError {
	fn from(error: wasmi::errors::LinkerError) -> Self {
		Self::Trap(error.to_string())
	}
}

/// Whether a shim's import signature is `(i32) -> i32`.
fn i32_to_i32(function: &rt::FuncType) -> bool {
	function.params() == [rt::ValType::I32] && function.results() == [rt::ValType::I32]
}

fn results(function: &rt::FuncType) -> Vec<rt::ValType> {
	function.results().to_vec()
}

#[allow(
	clippy::trivially_copy_pass_by_ref,
	reason = "the compiled engine's value types are not `Copy`; both engines take a reference"
)]
fn zero(ty: &rt::ValType) -> rt::Val {
	rt::Val::default_for_ty(*ty)
}

/// [`ResourceLimits`], as the interpreter's limiter.
#[derive(Debug)]
struct Limits;

impl ResourceLimiter for Limits {
	fn memory_growing(
		&mut self,
		_current: usize,
		desired: usize,
		_maximum: Option<usize>,
	) -> Result<bool, LimiterError> {
		if !ResourceLimits::memory_allowed(desired) {
			return Err(LimiterError::ResourceLimiterDeniedAllocation);
		}

		Ok(true)
	}

	fn table_growing(
		&mut self,
		_current: usize,
		desired: usize,
		_maximum: Option<usize>,
	) -> Result<bool, LimiterError> {
		if !ResourceLimits::table_allowed(desired) {
			return Err(LimiterError::ResourceLimiterDeniedAllocation);
		}

		Ok(true)
	}

	// Keep the trait's default grow-failure callbacks: converting every failure
	// into a limiter trap would hide OutOfFuel and change guest-declared
	// maxima.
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
