//! Binary plugin imports, versioned separately from the renderer.
//!
//! Import module: `leptoskit_plugins_v1`.
//! `resolve(ptr,len) -> i64`: host-assigned ID or encoded error.
//! `submit(plugin,method,ptr,len) -> i64`: positive call ID or encoded error.
//! `result_len(id) -> i64`: bytes, -1 pending, or encoded error.
//! `take_result(id,ptr,capacity) -> i64`: copies and consumes; same status.
//! `cancel(id) -> i32`: 0 or encoded error.
//! `event_info(ptr) -> i32`: writes 12 LE bytes (plugin,kind,len), 1 if
//! present, 0 if empty. `take_event(ptr,capacity) -> i64`: copies/consumes.
//! Errors encode as `-(code + 1)`, preserving -1 for pending/empty.
//! Invalid memory ranges trap without consuming the response/event.

use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::PluginId;

use crate::Access;
use crate::Fault;
use crate::host_trap;

/// The import module the plugin functions link under.
pub(crate) const MODULE: &str = "leptoskit_plugins_v1";

/// Fuel charged for each host call that copies guest or reply bytes.
const COPY_CALL_FUEL: u64 = 64;
/// Bytes a host copy may move per unit of fuel, roughly matching what one
/// interpreted instruction costs in time.
const BYTES_PER_FUEL: u64 = 8;

fn status(error: Error) -> i64 {
	-i64::from(error as i32) - 1
}

/// Charges host copies against the entry point's fuel. The interpreter only
/// meters guest instructions, so without this a guest looping over `submit`
/// and `cancel` could copy megabytes per instruction until the budget ran
/// out, hanging the thread it runs on.
fn charge_copy(access: &mut impl Access, bytes: usize) -> Result<(), Fault> {
	access.charge_fuel(COPY_CALL_FUEL.saturating_add(bytes as u64 / BYTES_PER_FUEL))
}

/// The guest's memory, which every plugin call that copies needs.
fn memory(memory: Option<&mut [u8]>) -> Result<&mut [u8], Fault> {
	memory.ok_or_else(|| host_trap("plugin guest must export memory").into())
}

/// `resolve(ptr, len)`.
pub(crate) fn resolve(access: &mut impl Access, ptr: i32, len: i32) -> Result<i64, Fault> {
	// Plugin names are setup metadata; limit work even for a hostile guest.
	if len as u32 > 256 {
		return Ok(status(Error::TooLarge));
	}

	let (memory_bytes, state) = access.split();
	let start = ptr as u32 as usize;
	let bytes = memory(memory_bytes)?
		.get(start..start.saturating_add(len as u32 as usize))
		.ok_or_else(|| host_trap("plugin name outside guest memory"))?;
	let Ok(name) = std::str::from_utf8(bytes) else {
		return Ok(status(Error::InvalidArgument));
	};
	Ok(state
		.plugins
		.resolve(name)
		.map_or_else(|| status(Error::Unavailable), |id| i64::from(id.0)))
}

/// `submit(plugin, method, ptr, len)`.
pub(crate) fn submit(
	access: &mut impl Access,
	plugin: i32,
	method: i32,
	ptr: i32,
	len: i32,
) -> Result<i64, Fault> {
	let plugin = PluginId(plugin as u32);
	let method = MethodId(method as u32);
	let len = len as u32 as usize;

	if let Err(error) = access.state().plugins.check_call(plugin, method, len) {
		return Ok(status(error));
	}

	charge_copy(access, len)?;
	let (memory_bytes, state) = access.split();
	let start = ptr as u32 as usize;
	let input = memory(memory_bytes)?
		.get(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin payload outside guest memory"))?;
	// The sole guest -> host payload copy. Ownership then moves to native code.
	let payload = Bytes::copy_from_slice(input);
	Ok(state
		.plugins
		.submit(plugin, method, payload)
		.map_or_else(status, |id| id.0 as i64))
}

/// `result_len(id)`.
pub(crate) fn result_len(access: &impl Access, id: i64) -> i64 {
	match access.state().plugins.result(CallId(id as u64)) {
		Ok(Some(Ok(bytes))) => bytes.len() as i64,
		Ok(None) => -1,
		Ok(Some(Err(error))) => status(*error),
		Err(error) => status(error),
	}
}

/// `take_result(id, ptr, capacity)`.
pub(crate) fn take_result(
	access: &mut impl Access,
	id: i64,
	ptr: i32,
	capacity: i32,
) -> Result<i64, Fault> {
	let id = CallId(id as u64);

	let reply = match access.state().plugins.result(id) {
		Ok(Some(Ok(bytes))) if bytes.len() <= capacity as u32 as usize => bytes.len(),
		_ => 0,
	};

	charge_copy(access, reply)?;
	// Split the guest's memory and host state so output can borrow the
	// original Bytes without cloning a handle or promoting its shared owner.
	let (memory_bytes, state) = access.split();
	let memory = memory(memory_bytes)?;

	let bytes = match state.plugins.result(id) {
		Ok(Some(Ok(bytes))) => bytes,
		Ok(None) => return Ok(-1),
		Ok(Some(Err(error))) => {
			let code = status(*error);
			let _ = state.plugins.take_result(id);
			return Ok(code);
		}
		Err(error) => return Ok(status(error)),
	};

	if bytes.len() > capacity as u32 as usize {
		return Ok(status(Error::TooLarge));
	}

	let len = bytes.len();
	let start = ptr as u32 as usize;
	let output = memory
		.get_mut(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin response destination outside guest memory"))?;
	output.copy_from_slice(bytes);
	state
		.plugins
		.take_result(id)
		.map_err(|error| host_trap(error.to_string()))?;
	Ok(len as i64)
}

/// `cancel(id)`.
pub(crate) fn cancel(access: &mut impl Access, id: i64) -> i32 {
	access
		.state_mut()
		.plugins
		.cancel(CallId(id as u64))
		.map_or_else(|error| status(error) as i32, |()| 0)
}

/// `event_info(ptr)`.
pub(crate) fn event_info(access: &mut impl Access, ptr: i32) -> Result<i32, Fault> {
	let Some(event) = access.state().plugins.event() else {
		return Ok(0);
	};
	let mut info = [0_u8; 12];
	info[..4].copy_from_slice(&event.plugin.0.to_le_bytes());
	info[4..8].copy_from_slice(&event.kind.to_le_bytes());
	info[8..].copy_from_slice(&(event.payload.len() as u32).to_le_bytes());
	let start = ptr as u32 as usize;
	memory(access.split().0)?
		.get_mut(start..start.saturating_add(info.len()))
		.ok_or_else(|| host_trap("plugin event info destination outside guest memory"))?
		.copy_from_slice(&info);

	Ok(1)
}

/// `take_event(ptr, capacity)`.
pub(crate) fn take_event(access: &mut impl Access, ptr: i32, capacity: i32) -> Result<i64, Fault> {
	let pending = access
		.state()
		.plugins
		.event()
		.map(|event| event.payload.len())
		.filter(|len| *len <= capacity as u32 as usize)
		.unwrap_or(0);
	charge_copy(access, pending)?;
	let (memory_bytes, state) = access.split();
	let memory = memory(memory_bytes)?;
	let Some(event) = state.plugins.event() else {
		return Ok(-1);
	};

	if event.payload.len() > capacity as u32 as usize {
		return Ok(status(Error::TooLarge));
	}

	let len = event.payload.len();
	let start = ptr as u32 as usize;
	let output = memory
		.get_mut(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin event destination outside guest memory"))?;
	output.copy_from_slice(&event.payload);
	state.plugins.next_event();
	Ok(len as i64)
}
