//! The guest compiled to machine code, which release builds package for the
//! hosts that run it in place of interpreting its wasm.

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;

use super::Target;
use super::registry::Registry;

/// The host feature that runs the guest as machine code, for the builds
/// that package it beside a host that loads its guest through
/// `leptoskit_bridge_ffi`: release builds for Android and macOS, whose bridge
/// has the `compiled` feature. A distributed Mac app runs under the hardened
/// runtime, so `leptoskit publish macos` signs it with the entitlement that
/// allows the executable memory machine code needs
/// ([`crate::native::desktop::distribution_entitlements`]). iOS forbids that
/// memory, so the other Apple hosts interpret the guest.
pub(super) fn bridge_feature(registry: &Registry, target: Target, release: bool) -> Option<&str> {
	(release && (target.is_android() || target == Target::Macos))
		.then_some(registry.compiled_feature.as_deref())
		.flatten()
}

/// Where a build that packages the guest as machine code for a bridge host
/// ([`bridge_feature`]) puts it. The registrant embeds the file.
pub(super) fn bridge_package(
	root: &Path,
	registry: &Registry,
	target: Target,
	release: bool,
) -> Option<PathBuf> {
	bridge_feature(registry, target, release)
		.map(|_| super::generated_dir(root, target).join("app.cwasm"))
}

/// Removes the package an earlier build wrote at `path`, so machine code
/// compiled from an earlier guest never ships with the one built now.
pub(super) fn remove(path: &Path) -> Result<()> {
	match std::fs::remove_file(path) {
		Ok(()) => Ok(()),

		Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
		Err(error) => Err(error).with_context(|| format!("remove {}", path.display())),
	}
}

/// Compiles the guest at `wasm` for `target` into a package at `path`,
/// which names the wasm it came from (`leptoskit_wasm::package`), and
/// returns whether it wrote one. A guest the compiler refuses gets no
/// package, with a warning, and the host interprets it as before.
pub(super) fn write(wasm: &Path, path: &Path, target: Target) -> Result<bool> {
	let wasm = std::fs::read(wasm).context("read the packaged guest")?;
	let started = std::time::Instant::now();

	match leptoskit_wasm::package(&wasm, target.rust()) {
		Ok(package) => {
			std::fs::write(path, package).with_context(|| format!("write {}", path.display()))?;
			println!(
				"compiled the guest to machine code in {:.1}s",
				started.elapsed().as_secs_f64()
			);

			Ok(true)
		}

		Err(error) => {
			eprintln!("warning: the guest will be interpreted: compiling it failed: {error}");

			Ok(false)
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The smallest valid guest: the wasm magic and version.
	const EMPTY_MODULE: &[u8] = b"\0asm\x01\0\0\0";

	#[test]
	fn packages_a_guest_and_skips_one_the_compiler_refuses() {
		let directory = std::env::temp_dir()
			.canonicalize()
			.unwrap()
			.join(format!("leptoskit-machine-code-{}", std::process::id()));
		std::fs::create_dir_all(&directory).unwrap();
		let wasm = directory.join("app.wasm");
		let package = directory.join("app.cwasm");

		std::fs::write(&wasm, EMPTY_MODULE).unwrap();
		assert!(write(&wasm, &package, Target::Android).unwrap());
		assert!(std::fs::read(&package).unwrap().starts_with(b"LKGUEST1"));

		remove(&package).unwrap();
		assert!(!package.exists());
		remove(&package).unwrap();

		std::fs::write(&wasm, b"not wasm").unwrap();
		assert!(!write(&wasm, &package, Target::Android).unwrap());
		assert!(!package.exists());
		std::fs::remove_dir_all(directory).unwrap();
	}

	#[test]
	fn precompiles_guest_for_ios_device_and_simulator_targets() {
		let device = leptoskit_wasm::precompile_ios(EMPTY_MODULE, false)
			.expect("iOS device AOT precompilation succeeds");
		let simulator = leptoskit_wasm::precompile_ios(EMPTY_MODULE, true)
			.expect("iOS simulator AOT precompilation succeeds");

		assert!(!device.is_empty());
		assert!(!simulator.is_empty());
		assert_ne!(device, EMPTY_MODULE);
		assert_ne!(simulator, EMPTY_MODULE);
	}
}
