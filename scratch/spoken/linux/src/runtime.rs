//! Assets shared by the desktop runner and its packaged executable.

use std::path::PathBuf;

use leptoskit::native::NativeBackend;
use leptoskit::wasm::WasmHost;

pub type AppResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Reads the packaged guest, falling back to the workspace development build.
pub fn guest(platform: &str) -> AppResult<Vec<u8>> {
	let packaged = packaged("app.wasm")?;

	match std::fs::read(&packaged) {
		Ok(wasm) => return Ok(wasm),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(error) => {
			return Err(format!("could not read {}: {error}", packaged.display()).into());
		}
	}

	let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
		.join("..")
		.join(".leptoskit")
		.join(platform)
		.join("assets/app.wasm");

	std::fs::read(&path)
		.map_err(|error| format!("could not read {}: {error}", path.display()).into())
}

/// Starts `wasm` on `backend`. A release build packages the guest compiled
/// to machine code beside it, which runs faster than the interpreter; a
/// build without it, or one this machine cannot run, runs `wasm`.
pub fn host<B: NativeBackend>(backend: B, wasm: &[u8]) -> AppResult<WasmHost<B>> {
	let compiled = if packaged("app.wasm")?.is_file() {
		std::fs::read(packaged("app.cwasm")?).ok()
	} else {
		None
	};

	// SAFETY: `leptoskit build` writes app.cwasm from the app.wasm beside
	// it, in the same step, and removes it from builds that have none.
	#[allow(unsafe_code, reason = "the machine code is the app's own build")]
	let host = unsafe { WasmHost::packaged(backend, wasm, compiled.as_deref()) }?;

	Ok(host)
}

/// Where the packaged executable keeps `name`.
fn packaged(name: &str) -> AppResult<PathBuf> {
	let executable = std::env::current_exe()?;

	Ok(executable
		.parent()
		.ok_or("the executable has no parent directory")?
		.join("assets")
		.join(name))
}
