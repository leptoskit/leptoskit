//! Running a test that changes the working directory in a process of its own.

/// Whether the calling test should run its body here: true in the child
/// process started for it, and false in the parent, which starts that child,
/// waits for it, and fails when it fails.
///
/// libtest runs every test as a thread of one process, and the working
/// directory belongs to the process. A test that changes it moves the
/// relative paths of every test running beside it, and the programs those
/// tests start inherit it: once the test deletes the directory, they can't
/// find their own working directory (`swift build` failed that way on main's
/// macOS runner on 2026-12-09). So a test that changes the working directory
/// starts with
/// `if !crate::test_process::alone(module_path!(), "its_name") { return; }`.
pub(crate) fn alone(module: &str, test: &str) -> bool {
	const MARK: &str = "LEPTOSKIT_TEST_ALONE";
	let module = module.split_once("::").map_or("", |(_, path)| path);
	let name = format!("{module}::{test}");

	if std::env::var_os(MARK).is_some_and(|marked| marked == name.as_str()) {
		return true;
	}

	let output = std::process::Command::new(std::env::current_exe().expect("the test executable"))
		.args([
			"--exact",
			&name,
			"--include-ignored",
			"--nocapture",
			"--test-threads=1",
		])
		.env(MARK, &name)
		.output()
		.expect("the test's own process starts");
	let stdout = String::from_utf8_lossy(&output.stdout);
	let stderr = String::from_utf8_lossy(&output.stderr);

	assert!(
		output.status.success() && stdout.contains("test result: ok. 1 passed"),
		"{name} failed in its own process:\n{stdout}\n{stderr}"
	);
	false
}
