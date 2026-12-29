//! Binary plugin imports, versioned separately from the renderer.
//!
//! Import module: `leptoskit_plugins_v1`.
//! `version() -> i32`: bridge protocol version.
//! `resolve(ptr,len) -> i64`: host-assigned ID or encoded error.
//! `submit(plugin,method,ptr,len) -> i64`: positive call ID or encoded error.
//! `result_len(id) -> i64`: bytes, -1 pending, or encoded error.
//! `take_result(id,ptr,capacity) -> i64`: copies and consumes; same status.
//! `cancel(id) -> i32`: 0 or encoded error.
//! `event_info(ptr) -> i32`: writes 12 LE bytes (plugin,kind,len), 1 if
//! present, 0 if empty. `take_event(ptr,capacity) -> i64`: copies/consumes.
//! Errors encode as `-(code + 1)`, preserving -1 for pending/empty.
//! Invalid memory ranges trap without consuming the response/event.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use leptoskit_bridge::Bytes;
use leptoskit_bridge::CallId;
use leptoskit_bridge::Error;
use leptoskit_bridge::MethodId;
use leptoskit_bridge::PluginId;
use leptoskit_trace::Input;
use leptoskit_trace::Observation;
use leptoskit_trace::sha256_hex;

use crate::Access;
use crate::Fault;
use crate::host_trap;
use crate::trace::Session;

/// Host-owned allowlist restricting which native plugins and methods a Wasm
/// guest may resolve or invoke.
///
/// Installed on [`crate::WasmHost`] via [`crate::WasmHost::set_plugin_policy`]
/// and automatically preserved across [`crate::WasmHost::replace_guest`] so a
/// code-push guest update can never widen its own host capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginPolicy {
	allowed_plugins: BTreeSet<String>,
	allowed_methods: BTreeMap<String, BTreeSet<u32>>,
}

impl PluginPolicy {
	/// Deny-all policy: refuses every plugin until explicitly granted.
	#[must_use]
	pub const fn deny_all() -> Self {
		Self {
			allowed_plugins: BTreeSet::new(),
			allowed_methods: BTreeMap::new(),
		}
	}

	/// Creates a policy permitting exactly the named plugins.
	#[must_use]
	pub fn from_plugins<I, S>(plugins: I) -> Self
	where
		I: IntoIterator<Item = S>,
		S: Into<String>,
	{
		Self {
			allowed_plugins: plugins.into_iter().map(Into::into).collect(),
			allowed_methods: BTreeMap::new(),
		}
	}

	/// Permits `plugin` (builder style).
	#[must_use]
	pub fn with_plugin(mut self, plugin: impl Into<String>) -> Self {
		self.allowed_plugins.insert(plugin.into());
		self
	}

	/// Permits `plugin` only for the given `methods` (builder style).
	#[must_use]
	pub fn with_methods<I>(mut self, plugin: impl Into<String>, methods: I) -> Self
	where
		I: IntoIterator<Item = u32>,
	{
		let name = plugin.into();
		self.allowed_plugins.insert(name.clone());
		self.allowed_methods
			.insert(name, methods.into_iter().collect());
		self
	}

	/// Whether `plugin` is allowed to be resolved by the guest.
	#[must_use]
	pub fn allows_plugin(&self, plugin: &str) -> bool {
		self.allowed_plugins.contains(plugin)
	}

	/// Whether `(plugin, method_id)` is allowed to be submitted by the guest.
	#[must_use]
	pub fn allows_method(&self, plugin: &str, method_id: u32) -> bool {
		if !self.allows_plugin(plugin) {
			return false;
		}

		self.allowed_methods
			.get(plugin)
			.is_none_or(|methods| methods.contains(&method_id))
	}
}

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

/// `version()`.
pub(crate) fn version(access: &mut impl Access) -> Result<i32, Fault> {
	if let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() {
		return replayer.expect_plugin_version();
	}

	let ver = leptoskit_bridge::VERSION as i32;

	if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
		recorder.record(Input::PluginVersion { version: ver });
	}

	Ok(ver)
}

/// `resolve(ptr, len)`.
pub(crate) fn resolve(access: &mut impl Access, ptr: i32, len: i32) -> Result<i64, Fault> {
	// Plugin names are setup metadata; limit work even for a hostile guest.
	if len as u32 > 256 {
		let code = status(Error::TooLarge);

		return finish_resolve_error(access, "", code);
	}

	let (memory_bytes, state) = access.split();
	let start = ptr as u32 as usize;
	let bytes = memory(memory_bytes)?
		.get(start..start.saturating_add(len as u32 as usize))
		.ok_or_else(|| host_trap("plugin name outside guest memory"))?;
	let Ok(name) = std::str::from_utf8(bytes) else {
		let code = status(Error::InvalidArgument);

		return finish_resolve_error(access, "", code);
	};

	if let Some(Session::Replaying(replayer)) = state.trace.as_mut() {
		return replayer.expect_plugin_resolve(name);
	}

	if let Some(policy) = &state.plugin_policy
		&& !policy.allows_plugin(name)
	{
		let code = status(Error::PermissionDenied);

		if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
			recorder.record(Input::PluginResolve {
				name: name.to_owned(),
				result: code,
			});
		}

		return Ok(code);
	}

	let result = state
		.plugins
		.resolve(name)
		.map_or_else(|| status(Error::Unavailable), |id| i64::from(id.0));

	if result >= 0 {
		state
			.resolved_plugin_names
			.insert(result as u32, name.to_owned());
	}

	if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
		if result >= 0 {
			recorder.remember_plugin_name(result as u32, name.to_owned());
		}

		recorder.record(Input::PluginResolve {
			name: name.to_owned(),
			result,
		});
	}

	Ok(result)
}

fn finish_resolve_error(access: &mut impl Access, name: &str, code: i64) -> Result<i64, Fault> {
	match access.state_mut().trace.as_mut() {
		Some(Session::Replaying(replayer)) => replayer.expect_plugin_resolve(name),
		Some(Session::Recording(recorder)) => {
			recorder.record(Input::PluginResolve {
				name: name.to_owned(),
				result: code,
			});
			Ok(code)
		}
		None => Ok(code),
	}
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

	if matches!(access.state().trace.as_ref(), Some(Session::Replaying(_))) {
		return replay_submit(access, plugin, method, ptr, len);
	}

	if let Some(policy) = &access.state().plugin_policy {
		let allowed = access
			.state()
			.resolved_plugin_names
			.get(&plugin.0)
			.is_some_and(|name| policy.allows_method(name, method.0));

		if !allowed {
			let code = status(Error::PermissionDenied);

			if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
				recorder.record(Input::PluginSubmit {
					plugin: plugin.0,
					method: method.0,
					result: code,
				});
			}

			return Ok(code);
		}
	}

	if let Err(error) = access.state().plugins.check_call(plugin, method, len) {
		let code = status(error);

		if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
			recorder.record(Input::PluginSubmit {
				plugin: plugin.0,
				method: method.0,
				result: code,
			});
		}

		return Ok(code);
	}

	charge_copy(access, len)?;
	let (memory_bytes, state) = access.split();
	let start = ptr as u32 as usize;
	let input = memory(memory_bytes)?
		.get(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin payload outside guest memory"))?;
	// The sole guest -> host payload copy. Ownership then moves to native code.
	let payload = Bytes::copy_from_slice(input);
	let recording = matches!(state.trace.as_ref(), Some(Session::Recording(_)));
	let digest = recording.then(|| sha256_hex(&payload));
	let result = state
		.plugins
		.submit(plugin, method, payload)
		.map_or_else(status, |id| id.0 as i64);

	if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
		recorder.record(Input::PluginSubmit {
			plugin: plugin.0,
			method: method.0,
			result,
		});
		let plugin_name = recorder.plugin_name(plugin.0);
		recorder.observe(Observation::PluginRequest {
			plugin: plugin.0,
			method: method.0,
			plugin_name,
			body_sha256: digest.expect("computed when recording"),
			body_len: len,
		});
	}

	Ok(result)
}

fn replay_submit(
	access: &mut impl Access,
	plugin: PluginId,
	method: MethodId,
	ptr: i32,
	len: usize,
) -> Result<i64, Fault> {
	let (result, expect_request_obs) = {
		let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() else {
			unreachable!("called only while replaying");
		};
		let result = replayer.expect_plugin_submit(plugin.0, method.0)?;
		let step = replayer.last_step();
		let has_obs = replayer.next_verifiable_observation().is_some_and(|entry| {
			entry.step == step && matches!(entry.observation, Observation::PluginRequest { .. })
		});
		(result, has_obs)
	};

	if expect_request_obs {
		charge_copy(access, len)?;
		let (memory_bytes, state) = access.split();
		let start = ptr as u32 as usize;
		let input = memory(memory_bytes)?
			.get(start..start.saturating_add(len))
			.ok_or_else(|| host_trap("plugin payload outside guest memory"))?;
		let digest = sha256_hex(input);

		if let Some(Session::Replaying(replayer)) = state.trace.as_mut() {
			replayer.verify_plugin_request(plugin.0, method.0, &digest, len)?;
		}
	}

	Ok(result)
}

/// `result_len(id)`.
pub(crate) fn result_len(access: &mut impl Access, id: i64) -> Result<i64, Fault> {
	let call_id = id as u64;

	if let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() {
		return replayer.expect_plugin_result_len(call_id);
	}

	let result = match access.state().plugins.result(CallId(call_id)) {
		Ok(Some(Ok(bytes))) => bytes.len() as i64,
		Ok(None) => -1,
		Ok(Some(Err(error))) => status(*error),
		Err(error) => status(error),
	};

	if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
		recorder.record(Input::PluginResultLen { call_id, result });
	}

	Ok(result)
}

/// `take_result(id, ptr, capacity)`.
pub(crate) fn take_result(
	access: &mut impl Access,
	id: i64,
	ptr: i32,
	capacity: i32,
) -> Result<i64, Fault> {
	let call_id = id as u64;

	if matches!(access.state().trace.as_ref(), Some(Session::Replaying(_))) {
		return replay_take_result(access, call_id, ptr, capacity);
	}

	let id = CallId(call_id);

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
		Ok(None) => {
			record_take_result(state, call_id, -1, Vec::new());
			return Ok(-1);
		}
		Ok(Some(Err(error))) => {
			let code = status(*error);
			let _ = state.plugins.take_result(id);
			record_take_result(state, call_id, code, Vec::new());
			return Ok(code);
		}
		Err(error) => {
			let code = status(error);
			record_take_result(state, call_id, code, Vec::new());
			return Ok(code);
		}
	};

	if bytes.len() > capacity as u32 as usize {
		let code = status(Error::TooLarge);
		record_take_result(state, call_id, code, Vec::new());

		return Ok(code);
	}

	let len = bytes.len();
	let start = ptr as u32 as usize;
	let output = memory
		.get_mut(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin response destination outside guest memory"))?;
	output.copy_from_slice(bytes);
	let recorded_bytes = if matches!(state.trace.as_ref(), Some(Session::Recording(_))) {
		bytes.to_vec()
	} else {
		Vec::new()
	};

	state
		.plugins
		.take_result(id)
		.map_err(|error| host_trap(error.to_string()))?;
	record_take_result(state, call_id, len as i64, recorded_bytes);
	Ok(len as i64)
}

fn record_take_result(state: &mut crate::HostState, call_id: u64, result: i64, bytes: Vec<u8>) {
	if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
		recorder.record(Input::PluginTakeResult {
			call_id,
			result,
			bytes,
		});
	}
}

fn replay_take_result(
	access: &mut impl Access,
	call_id: u64,
	ptr: i32,
	capacity: i32,
) -> Result<i64, Fault> {
	let (result, bytes) = {
		let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() else {
			unreachable!("called only while replaying");
		};
		replayer.expect_plugin_take_result(call_id)?
	};

	let cap = capacity as u32 as usize;
	let copy_len = if result > 0 && bytes.len() <= cap {
		bytes.len()
	} else {
		0
	};

	charge_copy(access, copy_len)?;

	let (memory_bytes, _state) = access.split();
	let memory = memory(memory_bytes)?;

	if result > 0 {
		if bytes.len() > cap {
			return Ok(status(Error::TooLarge));
		}

		let start = ptr as u32 as usize;
		let output = memory
			.get_mut(start..start.saturating_add(bytes.len()))
			.ok_or_else(|| host_trap("plugin response destination outside guest memory"))?;
		output.copy_from_slice(&bytes);
	}

	Ok(result)
}

/// `cancel(id)`.
pub(crate) fn cancel(access: &mut impl Access, id: i64) -> Result<i32, Fault> {
	let call_id = id as u64;

	if let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() {
		return replayer.expect_plugin_cancel(call_id);
	}

	let result = access
		.state_mut()
		.plugins
		.cancel(CallId(call_id))
		.map_or_else(|error| status(error) as i32, |()| 0);

	if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
		recorder.record(Input::PluginCancel { call_id, result });
	}

	Ok(result)
}

/// `event_info(ptr)`.
pub(crate) fn event_info(access: &mut impl Access, ptr: i32) -> Result<i32, Fault> {
	if matches!(access.state().trace.as_ref(), Some(Session::Replaying(_))) {
		let (result, info) = {
			let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() else {
				unreachable!("checked above");
			};
			replayer.expect_plugin_event_info()?
		};

		if let Some(info) = info {
			let start = ptr as u32 as usize;
			memory(access.split().0)?
				.get_mut(start..start.saturating_add(info.len()))
				.ok_or_else(|| host_trap("plugin event info destination outside guest memory"))?
				.copy_from_slice(&info);
		}

		return Ok(result);
	}

	let Some(event) = access.state().plugins.event() else {
		if let Some(Session::Recording(recorder)) = access.state_mut().trace.as_mut() {
			recorder.record(Input::PluginEventInfo {
				result: 0,
				info: None,
			});
		}

		return Ok(0);
	};

	let mut info = [0_u8; 12];
	info[..4].copy_from_slice(&event.plugin.0.to_le_bytes());
	info[4..8].copy_from_slice(&event.kind.to_le_bytes());
	info[8..].copy_from_slice(&(event.payload.len() as u32).to_le_bytes());
	let start = ptr as u32 as usize;
	let (memory_bytes, state) = access.split();
	memory(memory_bytes)?
		.get_mut(start..start.saturating_add(info.len()))
		.ok_or_else(|| host_trap("plugin event info destination outside guest memory"))?
		.copy_from_slice(&info);

	if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
		recorder.record(Input::PluginEventInfo {
			result: 1,
			info: Some(info),
		});
	}

	Ok(1)
}

/// `take_event(ptr, capacity)`.
pub(crate) fn take_event(access: &mut impl Access, ptr: i32, capacity: i32) -> Result<i64, Fault> {
	if matches!(access.state().trace.as_ref(), Some(Session::Replaying(_))) {
		return replay_take_event(access, ptr, capacity);
	}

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
		record_take_event(state, -1, Vec::new());

		return Ok(-1);
	};

	if event.payload.len() > capacity as u32 as usize {
		let code = status(Error::TooLarge);
		record_take_event(state, code, Vec::new());

		return Ok(code);
	}

	let len = event.payload.len();
	let start = ptr as u32 as usize;
	let output = memory
		.get_mut(start..start.saturating_add(len))
		.ok_or_else(|| host_trap("plugin event destination outside guest memory"))?;
	output.copy_from_slice(&event.payload);
	let recorded_bytes = if matches!(state.trace.as_ref(), Some(Session::Recording(_))) {
		event.payload.to_vec()
	} else {
		Vec::new()
	};

	state.plugins.next_event();
	record_take_event(state, len as i64, recorded_bytes);
	Ok(len as i64)
}

fn record_take_event(state: &mut crate::HostState, result: i64, bytes: Vec<u8>) {
	if let Some(Session::Recording(recorder)) = state.trace.as_mut() {
		recorder.record(Input::PluginTakeEvent { result, bytes });
	}
}

fn replay_take_event(access: &mut impl Access, ptr: i32, capacity: i32) -> Result<i64, Fault> {
	let (result, bytes) = {
		let Some(Session::Replaying(replayer)) = access.state_mut().trace.as_mut() else {
			unreachable!("called only while replaying");
		};
		replayer.expect_plugin_take_event()?
	};

	let cap = capacity as u32 as usize;
	let copy_len = if result > 0 && bytes.len() <= cap {
		bytes.len()
	} else {
		0
	};

	charge_copy(access, copy_len)?;

	let (memory_bytes, _state) = access.split();
	let memory = memory(memory_bytes)?;

	if result > 0 {
		if bytes.len() > cap {
			return Ok(status(Error::TooLarge));
		}

		let start = ptr as u32 as usize;
		let output = memory
			.get_mut(start..start.saturating_add(bytes.len()))
			.ok_or_else(|| host_trap("plugin event destination outside guest memory"))?;
		output.copy_from_slice(&bytes);
	}

	Ok(result)
}
