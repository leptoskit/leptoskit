//! Standalone Wasm32 and native probe for the portable deterministic kernel.
//!
//! Built with `--target wasm32-unknown-unknown --no-default-features --release` and
//! executed inside Wasmtime by `reproducibility` to prove bit-for-bit hash parity
//! against the host CPU.

#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
	fn host_emit(ptr: *const u8, len: usize);
}

/// Evaluates every pinned fixture inside Wasm32 and writes the JSON report back to the host.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn repro_run() -> i32 {
	let Ok(report) = leptoskit_model_tool::repro::evaluate_suite() else {
		return 1;
	};
	let Ok(bytes) = serde_json::to_vec(&report) else {
		return 2;
	};
	// SAFETY: `bytes` is a valid, live slice in Wasm linear memory for the duration of the call.
	unsafe {
		host_emit(bytes.as_ptr(), bytes.len());
	}
	0
}

/// Evaluates the portable Slice 8 bake and alpha-card fixtures inside Wasm32.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn bake_repro_run() -> i32 {
	let Ok(report) = leptoskit_model_tool::bake::evaluate_portable_repro() else {
		return 1;
	};
	let Ok(bytes) = serde_json::to_vec(&report) else {
		return 2;
	};
	// SAFETY: `bytes` is a valid, live slice in Wasm linear memory for the duration of the call.
	unsafe {
		host_emit(bytes.as_ptr(), bytes.len());
	}
	0
}

/// Evaluates the portable Slice 7 cloth pipeline fixture inside Wasm32.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn cloth_repro_run() -> i32 {
	let Ok(report) = leptoskit_model_tool::cloth::evaluate_portable_repro() else {
		return 1;
	};
	let Ok(bytes) = serde_json::to_vec(&report) else {
		return 2;
	};
	// SAFETY: `bytes` is a valid, live slice in Wasm linear memory for the duration of the call.
	unsafe {
		host_emit(bytes.as_ptr(), bytes.len());
	}
	0
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
	let report = leptoskit_model_tool::repro::evaluate_suite()?;
	println!("{}", serde_json::to_string_pretty(&report)?);
	Ok(())
}
