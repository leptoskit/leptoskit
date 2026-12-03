//! Tolerated wasm-bindgen runtime shims.
//!
//! A native guest's dependency graph can link wasm-bindgen runtime imports
//! even when the guest never calls a browser API: upstream `reactive_graph`,
//! which the file router brings into guests, keeps an `#[allow(unused)]`
//! console-warn helper behind an unconditional `wasm32-unknown-unknown`
//! dependency on web-sys, and rustc emits an import for every linked extern.
//! `leptos` itself turns on `any_spawner`'s wasm-bindgen executor and
//! `server_fn`'s browser client unconditionally, so a guest that uses its
//! signals links js-sys futures and stream glue too. Those imports are
//! reachable only through function tables and wasm-bindgen's own exports,
//! which JavaScript calls; nothing a native host calls reaches them.
//!
//! The interpreter resolves a small set of shims that do something harmless
//! (discard, report through the host, or grow the notional externref
//! table). Every other function import from wasm-bindgen's own modules links
//! to a trap that names it, because reaching one means the guest tried to do
//! browser work and the native runtime has no JavaScript to call into.
//! Imports from any other module still fail instantiation with the engine's
//! own unresolved-import error.

use super::HostState;
use super::HostTrap;
use super::host_trap;

/// What the host does when the guest calls a shim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Behavior {
	/// Records nothing: the shim's effect exists only in a browser.
	Discard,
	/// Reports the call through the host log; the browser value behind the
	/// argument is an opaque table index the native runtime never populated.
	Report,
	/// Grows the notional externref table and returns its previous length.
	Grow,
	/// Traps: reaching this shim means the guest tried to do browser work.
	Trap(&'static str),
}

/// What reaching any other wasm-bindgen import means.
const BROWSER_WORK: &str = "the guest called browser-only wasm-bindgen glue, which the native \
                            runtime has no JavaScript for";

/// Reporting shim calls logged per host before the rest go unreported.
const MAX_REPORTED_SHIMS: u32 = 16;

/// What calling the externref grow shim with another signature means.
const GROW_SIGNATURE: &str = "the guest imported the externref table grow shim with a signature \
                              other than wasm-bindgen's `(i32) -> i32`";

/// Maps one wasm-bindgen import to its host behavior. `None` for imports
/// from other modules, which stay unresolved.
pub(crate) fn behavior(module: &str, name: &str) -> Option<Behavior> {
	if module == "__wbindgen_externref_xform__" {
		return Some(match name {
			"__wbindgen_externref_table_grow" => Behavior::Grow,
			"__wbindgen_externref_table_set_null" => Behavior::Discard,
			_ => Behavior::Trap(BROWSER_WORK),
		});
	}

	if module != "__wbindgen_placeholder__" {
		return None;
	}

	match name {
		"__wbindgen_describe"
		| "__wbindgen_describe_generic_import"
		| "__wbindgen_object_drop_ref" => Some(Behavior::Discard),

		_ if name.starts_with("__wbg_warn_") => Some(Behavior::Report),

		_ if name.starts_with("__wbg___wbindgen_throw") => {
			Some(Behavior::Trap(
				"the guest threw through wasm-bindgen; the panic message is in the browser-only \
				 ABI",
			))
		}

		_ if name.starts_with("__wbg___wbindgen_jspi_spawn_poll") => {
			Some(Behavior::Trap(
				"wasm-bindgen JSPI futures are unavailable in the native runtime",
			))
		}

		_ => Some(Behavior::Trap(BROWSER_WORK)),
	}
}

/// The behavior of a shim whose import signature is `(i32) -> i32` when
/// `i32_to_i32`: the counter is an `i32` table index, and any other
/// signature would hand the guest a forged value, such as a funcref naming no
/// function.
pub(crate) fn checked(behavior: Behavior, i32_to_i32: bool) -> Behavior {
	if behavior == Behavior::Grow && !i32_to_i32 {
		Behavior::Trap(GROW_SIGNATURE)
	} else {
		behavior
	}
}

/// Runs one shim call. `Some` is the grow shim's first result; every other
/// result slot takes its type's zero value.
pub(crate) fn call(
	state: &mut HostState,
	behavior: Behavior,
	name: &str,
) -> Result<Option<i32>, HostTrap> {
	match behavior {
		Behavior::Discard => Ok(None),
		Behavior::Report => {
			let reported = state.reported_shims;
			if reported < MAX_REPORTED_SHIMS {
				state.reported_shims = reported + 1;
				eprintln!("guest called {name}; the value lives in the browser-only ABI");
			}
			Ok(None)
		}
		Behavior::Grow => {
			let previous = state.externref_table;
			state.externref_table = previous.saturating_add(1);
			Ok(Some(previous))
		}
		Behavior::Trap(message) => Err(host_trap(format!("{message}: {name}"))),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wasm_bindgen_imports_are_shimmed_or_trap() {
		assert_eq!(
			behavior("__wbindgen_placeholder__", "__wbg_warn_13abc63e0d4b3527"),
			Some(Behavior::Report)
		);
		assert_eq!(
			behavior("__wbindgen_placeholder__", "__wbindgen_describe"),
			Some(Behavior::Discard)
		);
		assert_eq!(
			behavior(
				"__wbindgen_placeholder__",
				"__wbg___wbindgen_throw_41e9ee4f547fc59a"
			),
			Some(Behavior::Trap(
				"the guest threw through wasm-bindgen; the panic message is in the browser-only \
				 ABI"
			))
		);
		assert!(matches!(
			behavior(
				"__wbindgen_placeholder__",
				"__wbg___wbindgen_jspi_spawn_poll_4e3f923bdfe46933"
			),
			Some(Behavior::Trap(_))
		));
		assert_eq!(
			behavior(
				"__wbindgen_externref_xform__",
				"__wbindgen_externref_table_grow"
			),
			Some(Behavior::Grow)
		);
		assert_eq!(
			behavior(
				"__wbindgen_externref_xform__",
				"__wbindgen_externref_table_set_null"
			),
			Some(Behavior::Discard)
		);

		// Every other wasm-bindgen import is browser work, and traps.
		assert_eq!(
			behavior("__wbindgen_placeholder__", "__wbg_performance_now_1"),
			Some(Behavior::Trap(BROWSER_WORK))
		);
		assert_eq!(
			behavior(
				"__wbindgen_externref_xform__",
				"__wbindgen_externref_shrink"
			),
			Some(Behavior::Trap(BROWSER_WORK))
		);

		// Other modules stay unresolved.
		assert_eq!(behavior("leptoskit", "commit"), None);
		assert_eq!(behavior("env", "performance_now"), None);
		assert_eq!(
			behavior("__wbindgen_describe__", "__wbindgen_describe"),
			None
		);
	}
}
