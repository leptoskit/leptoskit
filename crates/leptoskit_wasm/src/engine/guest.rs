//! One instantiated guest and the entry points the host calls, written once
//! for every engine.
//!
//! Each engine module includes this file with its runtime named `rt` and
//! supplies what the runtimes spell differently: `Limits`, `LinkError`,
//! `instantiate`, `trap`, `fault`, `wasm_error`, `link_error`,
//! `i32_to_i32`, `results`, and `zero`.

use super::Limits;
use super::LinkError;
use super::rt;
use super::rt::Caller;
use super::rt::Extern;
use super::rt::Func;
use super::rt::Instance;
use super::rt::Linker;
use super::rt::Memory;
use super::rt::Store;
use super::rt::TypedFunc;
use super::rt::Val;
use crate::ABI_VERSION;
use crate::Access;
use crate::DEFAULT_FUEL_BUDGET;
use crate::Fault;
use crate::HostState;
use crate::WasmError;
use crate::host_trap;
use crate::imports;
use crate::in_export;
use crate::in_import;
use crate::plugins;
use crate::shims;

/// What the engine's store holds beside the host's state.
pub(crate) struct StoreData {
	state: HostState,
	/// The guest's exported memory, cached at instantiation or on the first
	/// import that needs it, whichever comes first.
	memory: Option<Memory>,
	limits: Limits,
}

/// `leptoskit_event`, typed, or untyped when a guest declares another
/// signature.
type EventExport = Result<TypedFunc<(i64, i32, i32, i32), i32>, Func>;

/// One instantiated module and the entry points the host calls.
pub(crate) struct Guest {
	store: Store<StoreData>,
	main: Result<TypedFunc<(), ()>, Func>,
	event: EventExport,
	alloc: Option<Result<TypedFunc<i32, i32>, Func>>,
	// Keep signature errors until wake: non-plugin modules need not export
	// callbacks, and optional poll errors must follow the readiness callback.
	plugins_ready: Option<Result<TypedFunc<(), ()>, rt::Error>>,
	plugins_poll: Option<Result<TypedFunc<(), ()>, rt::Error>>,
	/// Settles bound values after a turn. Optional, so guests built before it
	/// keep working.
	flush: Option<Result<TypedFunc<(), ()>, rt::Error>>,
	viewport: Option<TypedFunc<(f32, f32), ()>>,
	clock: Option<TypedFunc<i64, ()>>,
	system_back: Option<TypedFunc<(), i32>>,
	panic_info: Option<TypedFunc<(), i64>>,
}

impl Guest {
	/// Links the host functions, instantiates `module`, offers `wire_features`
	/// to `leptoskit_wire_features`, and checks the module's declared ABI
	/// version when it exports one.
	pub(crate) fn instantiate_with_features(
		engine: &rt::Engine,
		module: &rt::Module,
		wire_features: u64,
	) -> Result<Self, WasmError> {
		// Bundle byte limits and fuel do not bound runtime allocations. Install
		// both size and count limits before any guest allocation or start call.
		let mut store = Store::new(
			engine,
			StoreData {
				state: HostState::default(),
				memory: None,
				limits: Limits,
			},
		);
		store.limiter(|data| &mut data.limits);
		store
			.set_fuel(DEFAULT_FUEL_BUDGET)
			.map_err(super::wasm_error)?;

		let mut linker: Linker<StoreData> = Linker::new(engine);
		link_imports(&mut linker).map_err(super::link_error)?;
		link_plugins(&mut linker).map_err(super::link_error)?;
		link_shims(&mut linker, module).map_err(super::link_error)?;

		let instance =
			super::instantiate(&linker, &mut store, module).map_err(
				|error| match super::wasm_error(error) {
					WasmError::Trap(message) => WasmError::Compile(message),
					other => other,
				},
			)?;

		let main_raw = export_func(instance, &mut store, "leptoskit_main")?;
		let main = main_raw.typed(&store).map_err(|_| main_raw);
		let event_raw = export_func(instance, &mut store, "leptoskit_event")?;
		let event = event_raw.typed(&store).map_err(|_| event_raw);
		let alloc = optional_func(instance, &mut store, "leptoskit_alloc")
			.map(|func| func.typed(&store).map_err(|_| func));
		let plugins_ready = optional_func(instance, &mut store, "leptoskit_plugins_ready")
			.map(|func| func.typed(&store));
		let plugins_poll =
			optional_func(instance, &mut store, "leptoskit_poll").map(|func| func.typed(&store));
		let flush =
			optional_func(instance, &mut store, "leptoskit_flush").map(|func| func.typed(&store));
		let viewport = optional_func(instance, &mut store, "leptoskit_viewport")
			.map(|func| func.typed(&store))
			.transpose()
			.map_err(|_| {
				WasmError::Compile(
					"leptoskit_viewport must take (f32, f32) and return nothing".to_owned(),
				)
			})?;

		let clock = optional_func(instance, &mut store, "leptoskit_clock")
			.map(|func| func.typed(&store))
			.transpose()
			.map_err(|_| {
				WasmError::Compile("leptoskit_clock must take an i64 and return nothing".to_owned())
			})?;
		let system_back = optional_func(instance, &mut store, "leptoskit_system_back")
			.map(|func| func.typed(&store))
			.transpose()
			.map_err(|_| {
				WasmError::Compile(
					"leptoskit_system_back must take nothing and return an i32".to_owned(),
				)
			})?;
		let panic_info = optional_func(instance, &mut store, "leptoskit_panic_info")
			.map(|func| func.typed(&store))
			.transpose()
			.map_err(|_| {
				WasmError::Compile(
					"leptoskit_panic_info must take nothing and return an i64".to_owned(),
				)
			})?;

		let memory = instance
			.get_export(&mut store, "memory")
			.and_then(Extern::into_memory);
		store.data_mut().memory = memory;

		validate_abi(instance, &mut store)?;
		offer_wire_features(instance, &mut store, wire_features)?;

		Ok(Self {
			store,
			main,
			event,
			alloc,
			plugins_ready,
			plugins_poll,
			flush,
			viewport,
			clock,
			system_back,
			panic_info,
		})
	}

	pub(crate) fn state(&self) -> &HostState {
		&self.store.data().state
	}

	pub(crate) fn state_mut(&mut self) -> &mut HostState {
		&mut self.store.data_mut().state
	}

	pub(crate) fn has_viewport(&self) -> bool {
		self.viewport.is_some()
	}

	/// `leptoskit_viewport(width, height)`, when the guest exports it.
	pub(crate) fn viewport(&mut self, width: f32, height: f32) -> Result<(), WasmError> {
		let Some(viewport) = &self.viewport else {
			return Ok(());
		};
		viewport
			.call(&mut self.store, (width, height))
			.map_err(super::wasm_error)
	}

	pub(crate) fn has_plugins_ready(&self) -> bool {
		self.plugins_ready.is_some()
	}

	/// Whether `leptoskit_plugins_ready` can be called: it is exported, with
	/// the signature the host calls.
	pub(crate) fn check_plugins_ready(&self) -> Result<(), WasmError> {
		self.plugins_ready
			.as_ref()
			.ok_or_else(|| WasmError::MissingExport("leptoskit_plugins_ready".to_owned()))?
			.as_ref()
			.map(|_| ())
			.map_err(|error| WasmError::Trap(error.to_string()))
	}

	/// `leptoskit_plugins_ready()`, after [`Self::check_plugins_ready`].
	pub(crate) fn plugins_ready(&mut self) -> Result<(), WasmError> {
		let Some(Ok(callback)) = &self.plugins_ready else {
			return self.check_plugins_ready();
		};
		callback
			.call(&mut self.store, ())
			.map_err(|error| in_export("leptoskit_plugins_ready", super::wasm_error(error)))
	}

	/// `leptoskit_poll()`, when the guest exports it.
	pub(crate) fn poll(&mut self) -> Result<(), WasmError> {
		match &self.plugins_poll {
			None => Ok(()),
			Some(Err(error)) => Err(WasmError::Trap(error.to_string())),
			Some(Ok(poll)) => poll
				.call(&mut self.store, ())
				.map_err(|error| in_export("leptoskit_poll", super::wasm_error(error))),
		}
	}

	pub(crate) fn has_system_back(&self) -> bool {
		self.system_back.is_some()
	}

	/// `leptoskit_system_back()`; `0` when the guest does not export it.
	pub(crate) fn system_back(&mut self) -> Result<i32, WasmError> {
		let Some(system_back) = &self.system_back else {
			return Ok(0);
		};
		system_back
			.call(&mut self.store, ())
			.map_err(super::wasm_error)
	}

	/// `leptoskit_flush()`, when the guest exports it.
	pub(crate) fn flush(&mut self) -> Result<(), WasmError> {
		match &self.flush {
			None => Ok(()),
			Some(Err(error)) => Err(WasmError::Trap(error.to_string())),
			Some(Ok(flush)) => flush
				.call(&mut self.store, ())
				.map_err(|error| in_export("leptoskit_flush", super::wasm_error(error))),
		}
	}

	pub(crate) fn fuel_left(&self) -> u64 {
		self.store.get_fuel().unwrap_or(0)
	}

	pub(crate) fn set_fuel(&mut self, fuel: u64) -> Result<(), WasmError> {
		self.store.set_fuel(fuel).map_err(super::wasm_error)
	}

	/// `leptoskit_main()`.
	pub(crate) fn main(&mut self) -> Result<(), WasmError> {
		match &self.main {
			Ok(typed) => typed.call(&mut self.store, ()),
			Err(func) => func.call(&mut self.store, &[], &mut []),
		}
		.map_err(super::wasm_error)
	}

	/// `leptoskit_event(id, kind, ptr, len)`.
	pub(crate) fn event(
		&mut self,
		wire_id: i64,
		code: i32,
		ptr: i32,
		len: i32,
	) -> Result<i32, WasmError> {
		match &self.event {
			Ok(typed) => typed
				.call(&mut self.store, (wire_id, code, ptr, len))
				.map_err(super::wasm_error),
			Err(func) => {
				let mut results = [Val::I32(0)];
				func.call(
					&mut self.store,
					&[
						Val::I64(wire_id),
						Val::I32(code),
						Val::I32(ptr),
						Val::I32(len),
					],
					&mut results,
				)
				.map_err(super::wasm_error)?;
				Ok(match results[0] {
					Val::I32(value) => value,
					_ => 0,
				})
			}
		}
	}

	/// Whether the guest exports `leptoskit_clock`.
	pub(crate) fn has_clock(&self) -> bool {
		self.clock.is_some()
	}

	/// `leptoskit_clock(ms)`, when the guest exports it.
	pub(crate) fn clock(&mut self, ms: i64) -> Result<(), WasmError> {
		let Some(clock) = &self.clock else {
			return Ok(());
		};
		clock.call(&mut self.store, ms).map_err(super::wasm_error)
	}

	/// Calls the optional `leptoskit_panic_info() -> i64` export after a trap
	/// and reads the UTF-8 buffer from linear memory.
	pub(crate) fn read_panic_info(&mut self) -> Option<Vec<u8>> {
		const PANIC_READ_FUEL: u64 = 10_000;
		const MAX_PANIC_BYTES: usize = 16 * 1024;

		let Some(panic_info) = &self.panic_info else {
			return None;
		};
		let previous_fuel = self.store.get_fuel().ok();
		let _ = self.store.set_fuel(PANIC_READ_FUEL);
		let packed = panic_info.call(&mut self.store, ()).ok();

		if let Some(fuel) = previous_fuel {
			let _ = self.store.set_fuel(fuel);
		}

		let raw = packed?.cast_unsigned();
		let ptr = (raw >> 32) as usize;
		let len = (raw & 0xffff_ffff) as usize;

		if len == 0 || len > MAX_PANIC_BYTES {
			return None;
		}

		let memory = self.store.data().memory?;
		let end = ptr.checked_add(len)?;
		memory.data(&self.store).get(ptr..end).map(<[u8]>::to_vec)
	}

	pub(crate) fn has_alloc(&self) -> bool {
		self.alloc.is_some()
	}

	/// `leptoskit_alloc(len)`: the pointer, or `None` when an untyped
	/// allocator returned something other than an `i32`.
	pub(crate) fn alloc(&mut self, len: u32) -> Result<Option<u32>, WasmError> {
		match &self.alloc {
			None => Err(WasmError::MissingExport("leptoskit_alloc".to_owned())),
			Some(Ok(typed)) => typed
				.call(&mut self.store, len as i32)
				.map(|ptr| Some(ptr as u32))
				.map_err(super::wasm_error),
			Some(Err(func)) => {
				let mut pointer = [Val::I32(0)];
				func.call(&mut self.store, &[Val::I32(len as i32)], &mut pointer)
					.map_err(super::wasm_error)?;
				Ok(match pointer[0] {
					Val::I32(ptr) => Some(ptr as u32),
					_ => None,
				})
			}
		}
	}

	/// Copies `bytes` into the guest's memory at `ptr`.
	pub(crate) fn write(&mut self, ptr: u32, bytes: &[u8]) -> Result<(), WasmError> {
		let memory = self
			.store
			.data()
			.memory
			.ok_or_else(|| WasmError::MissingExport("memory".to_owned()))?;
		memory
			.write(&mut self.store, ptr as usize, bytes)
			.map_err(|error| WasmError::Trap(error.to_string()))
	}
}

impl Access for Caller<'_, StoreData> {
	fn state(&self) -> &HostState {
		&self.data().state
	}

	fn state_mut(&mut self) -> &mut HostState {
		&mut self.data_mut().state
	}

	fn split(&mut self) -> (Option<&mut [u8]>, &mut HostState) {
		match caller_memory(self) {
			Some(memory) => {
				let (bytes, data) = memory.data_and_store_mut(self);
				(Some(bytes), &mut data.state)
			}
			None => (None, &mut self.data_mut().state),
		}
	}

	fn charge_fuel(&mut self, fuel: u64) -> Result<(), Fault> {
		let left = self
			.get_fuel()
			.map_err(|error| host_trap(error.to_string()))?;
		let remaining = left.checked_sub(fuel).ok_or(Fault::OutOfFuel)?;
		self.set_fuel(remaining)
			.map_err(|error| host_trap(error.to_string()).into())
	}
}

/// The guest's memory, cached on first use.
fn caller_memory(caller: &mut Caller<'_, StoreData>) -> Option<Memory> {
	if let Some(memory) = caller.data().memory {
		return Some(memory);
	}

	// A module's start function can call imports before instantiation returns.
	// Cache its stable memory handle then, never a pointer invalidated by grow.
	let memory = caller.get_export("memory").and_then(Extern::into_memory)?;
	caller.data_mut().memory = Some(memory);
	Some(memory)
}

/// Links the rendering imports. Each names itself in front of its traps, so
/// a failure reads `node_set_props: …` rather than only what went wrong.
fn link_imports(linker: &mut Linker<StoreData>) -> Result<(), LinkError> {
	linker.func_wrap(
		"leptoskit",
		"node_create",
		|mut caller: Caller<'_, StoreData>, id: i64, kind: i32| {
			imports::node_create(caller.state_mut(), id, kind)
				.map_err(|trap| super::trap(in_import("node_create", &trap)))
		},
	)?;
	linker.func_wrap(
		"leptoskit",
		"node_set_props",
		|mut caller: Caller<'_, StoreData>, id: i64, ptr: i32, len: i32| {
			imports::node_set_props(&mut caller, id, ptr, len)
				.map_err(|trap| super::trap(in_import("node_set_props", &trap)))
		},
	)?;
	linker.func_wrap(
		"leptoskit",
		"node_insert",
		|mut caller: Caller<'_, StoreData>, parent: i64, child: i64, index: i32| {
			imports::node_insert(caller.state_mut(), parent, child, index)
				.map_err(|trap| super::trap(in_import("node_insert", &trap)))
		},
	)?;
	linker.func_wrap(
		"leptoskit",
		"node_remove",
		|mut caller: Caller<'_, StoreData>, parent: i64, child: i64| {
			imports::node_remove(caller.state_mut(), parent, child)
				.map_err(|trap| super::trap(in_import("node_remove", &trap)))
		},
	)?;
	linker.func_wrap(
		"leptoskit",
		"node_delete",
		|mut caller: Caller<'_, StoreData>, id: i64| {
			imports::node_delete(caller.state_mut(), id)
				.map_err(|trap| super::trap(in_import("node_delete", &trap)))
		},
	)?;
	linker.func_wrap(
		"leptoskit",
		"commit",
		|mut caller: Caller<'_, StoreData>| {
			imports::commit(caller.state_mut())
				.map_err(|trap| super::trap(in_import("commit", &trap)))
		},
	)?;
	Ok(())
}

/// Links the plugin imports, versioned separately from the renderer.
fn link_plugins(linker: &mut Linker<StoreData>) -> Result<(), LinkError> {
	let module = plugins::MODULE;
	linker.func_wrap(module, "version", |mut caller: Caller<'_, StoreData>| {
		plugins::version(&mut caller).map_err(super::fault)
	})?;
	linker.func_wrap(
		module,
		"resolve",
		|mut caller: Caller<'_, StoreData>, ptr: i32, len: i32| {
			plugins::resolve(&mut caller, ptr, len).map_err(super::fault)
		},
	)?;
	linker.func_wrap(
		module,
		"submit",
		|mut caller: Caller<'_, StoreData>, plugin: i32, method: i32, ptr: i32, len: i32| {
			plugins::submit(&mut caller, plugin, method, ptr, len).map_err(super::fault)
		},
	)?;
	linker.func_wrap(
		module,
		"result_len",
		|mut caller: Caller<'_, StoreData>, id: i64| {
			plugins::result_len(&mut caller, id).map_err(super::fault)
		},
	)?;
	linker.func_wrap(
		module,
		"take_result",
		|mut caller: Caller<'_, StoreData>, id: i64, ptr: i32, capacity: i32| {
			plugins::take_result(&mut caller, id, ptr, capacity).map_err(super::fault)
		},
	)?;
	linker.func_wrap(
		module,
		"cancel",
		|mut caller: Caller<'_, StoreData>, id: i64| {
			plugins::cancel(&mut caller, id).map_err(super::fault)
		},
	)?;
	linker.func_wrap(
		module,
		"event_info",
		|mut caller: Caller<'_, StoreData>, ptr: i32| {
			plugins::event_info(&mut caller, ptr).map_err(super::fault)
		},
	)?;

	linker.func_wrap(
		module,
		"take_event",
		|mut caller: Caller<'_, StoreData>, ptr: i32, capacity: i32| {
			plugins::take_event(&mut caller, ptr, capacity).map_err(super::fault)
		},
	)?;
	Ok(())
}

/// Links the wasm-bindgen shims `module` imports; see [`shims`].
fn link_shims(linker: &mut Linker<StoreData>, module: &rt::Module) -> Result<(), LinkError> {
	for import in module.imports() {
		let Some(function) = import.ty().func().cloned() else {
			continue;
		};
		let module_name = import.module().to_owned();
		let name = import.name().to_owned();
		let Some(behavior) = shims::behavior(&module_name, &name) else {
			continue;
		};
		let behavior = shims::checked(behavior, super::i32_to_i32(&function));
		let results = super::results(&function);
		let shim_name = name.clone();
		linker.func_new(
			&module_name,
			&name,
			function,
			move |mut caller, _, slots| {
				let first =
					shims::call(caller.state_mut(), behavior, &shim_name).map_err(super::trap)?;

				// Every other slot takes its type's zero value: null for
				// references, so a shim never produces one the guest could
				// call through.
				for (index, (slot, ty)) in slots.iter_mut().zip(&results).enumerate() {
					*slot = match first {
						Some(value) if index == 0 => Val::I32(value),
						_ => super::zero(ty),
					};
				}

				Ok(())
			},
		)?;
	}

	Ok(())
}

fn export_func(
	instance: Instance,
	store: &mut Store<StoreData>,
	name: &str,
) -> Result<Func, WasmError> {
	optional_func(instance, store, name).ok_or_else(|| WasmError::MissingExport(name.to_owned()))
}

fn optional_func(instance: Instance, store: &mut Store<StoreData>, name: &str) -> Option<Func> {
	instance
		.get_export(&mut *store, name)
		.and_then(Extern::into_func)
}

/// Offers a module that exports `leptoskit_wire_features` the wire formats
/// this host reads beyond those every host reads, before any other entry
/// point. A module without the export sends only what every host reads.
fn offer_wire_features(
	instance: Instance,
	store: &mut Store<StoreData>,
	wire_features: u64,
) -> Result<(), WasmError> {
	let Some(function) = optional_func(instance, store, "leptoskit_wire_features") else {
		return Ok(());
	};
	let function = function.typed::<i64, ()>(&*store).map_err(|_| {
		WasmError::Compile("leptoskit_wire_features must take an i64 and return nothing".to_owned())
	})?;
	function
		.call(&mut *store, wire_features.cast_signed())
		.map_err(super::wasm_error)?;
	store.data_mut().state.wire_features = wire_features;
	Ok(())
}

fn validate_abi(instance: Instance, store: &mut Store<StoreData>) -> Result<(), WasmError> {
	if let Some(version_fn) = optional_func(instance, store, "leptoskit_abi_version") {
		let mut result = [Val::I32(0)];
		version_fn
			.call(&mut *store, &[], &mut result)
			.map_err(super::wasm_error)?;
		let Val::I32(found) = result[0] else {
			return Err(WasmError::Trap(
				"leptoskit_abi_version must return an i32".to_owned(),
			));
		};
		let found = found as u32;

		if found != ABI_VERSION {
			return Err(WasmError::AbiMismatch {
				expected: ABI_VERSION,
				found,
			});
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::rt::ValType;
	use super::*;

	#[test]
	fn zero_fills_each_slot_with_its_own_type() {
		use super::super::zero;

		assert!(matches!(zero(&ValType::I32), Val::I32(0)));
		assert!(matches!(zero(&ValType::I64), Val::I64(0)));
		assert!(matches!(zero(&ValType::F32), Val::F32(_)));
		assert!(matches!(zero(&ValType::F64), Val::F64(_)));
	}
}
