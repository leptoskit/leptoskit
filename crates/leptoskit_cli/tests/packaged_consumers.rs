//! Checks the external package acceptance harness without starting Cargo.

#[test]
fn packaged_consumer_harness_rejects_incomplete_evidence() {
	let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
	let bash = if cfg!(windows) {
		std::env::var_os("BASH")
			.filter(|value| std::path::Path::new(value).is_file())
			.or_else(|| {
				let git_bash = std::path::Path::new(r"C:\Program Files\Git\bin\bash.exe");
				git_bash
					.is_file()
					.then(|| git_bash.as_os_str().to_os_string())
			})
			.unwrap_or_else(|| std::ffi::OsString::from("bash"))
	} else {
		std::ffi::OsString::from("bash")
	};

	let output = std::process::Command::new(bash)
		.arg("setup/scripts/consumer_acceptance/test_acceptance.sh")
		.current_dir(root)
		.output()
		.expect("bash is required for package acceptance harness tests");
	assert!(
		output.status.success(),
		"{}\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr)
	);
}
