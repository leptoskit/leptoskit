fn main() {
	println!("cargo:rerun-if-changed=app.manifest");

	if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
		let manifest = std::path::PathBuf::from(
			std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets the manifest directory"),
		)
		.join("app.manifest");

		// Every executable this package builds needs the manifest: the
		// windows it opens require common controls version 6 and per-monitor
		// DPI awareness, which only the executable's manifest can request.
		// `rustc-link-arg` reaches all of them, including a library's unit
		// test harness, unlike `rustc-link-arg-tests`, which cargo rejects
		// unless the package has an integration test target (this one does
		// not).
		println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
		println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
	}
}
