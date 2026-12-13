//! Runs the production Kotlin/JNI callback adapter under JVM JNI checking.
#![cfg(all(feature = "app", any(target_os = "macos", target_os = "linux")))]

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

fn succeeds(command: &mut Command) {
	let output = command.output().expect("execute native toolchain command");
	assert!(
		output.status.success(),
		"{command:?}\nstdout:\n{}\nstderr:\n{}",
		String::from_utf8_lossy(&output.stdout),
		String::from_utf8_lossy(&output.stderr),
	);
	assert!(
		!String::from_utf8_lossy(&output.stdout).contains("WARNING in native method"),
		"JVM reported a JNI contract violation"
	);
}

fn find_tool(name: &str) -> Option<PathBuf> {
	let path = std::env::var_os("PATH")?;
	std::env::split_paths(&path)
		.map(|directory| directory.join(name))
		.find(|candidate| candidate.is_file())
}

fn try_tool_home(name: &str) -> Option<PathBuf> {
	let binary = find_tool(name)?;
	Some(binary.canonicalize().ok()?.parent()?.parent()?.to_owned())
}

fn try_java_home() -> Option<PathBuf> {
	if let Some(home) = std::env::var_os("JAVA_HOME") {
		let home = PathBuf::from(home);

		if home.join("bin").join("javac").is_file() {
			return Some(home);
		}
	}

	try_tool_home("javac")
}

/// The C++ compiler `CXX` names, as a path or as a bare name on `PATH` (CI
/// sets `CXX=g++`), or `c++` when `CXX` is unset.
fn cxx_compiler() -> Option<PathBuf> {
	let Some(compiler) = std::env::var_os("CXX") else {
		return find_tool("c++");
	};
	let compiler = PathBuf::from(compiler);

	if compiler.is_file() {
		return Some(compiler);
	}

	if compiler.components().count() == 1 {
		return compiler.to_str().and_then(find_tool);
	}

	None
}

fn has_cxx_compiler() -> bool {
	if cfg!(target_os = "macos") {
		Path::new("/usr/bin/xcrun").is_file()
	} else {
		cxx_compiler().is_some()
	}
}

fn cxx_command() -> Command {
	#[cfg(target_os = "macos")]
	{
		let mut command = Command::new("/usr/bin/xcrun");
		command.args(["--sdk", "macosx", "clang++"]);
		command
	}
	#[cfg(not(target_os = "macos"))]
	{
		Command::new(cxx_compiler().unwrap_or_else(|| PathBuf::from("c++")))
	}
}

fn retain_artifacts(directory: &Path) {
	let Some(destination) = std::env::var_os("LEPTOSKIT_JNI_TEST_ARTIFACT_DIR") else {
		return;
	};

	let destination = PathBuf::from(destination);
	std::fs::create_dir(&destination).expect("create fresh JNI artifact directory");

	for entry in std::fs::read_dir(directory).unwrap() {
		let path = entry.unwrap().path();
		std::fs::copy(&path, destination.join(path.file_name().unwrap())).unwrap();
	}
}

fn build_native_library(root: &Path, directory: &Path, jdk: &Path) {
	let (platform, library, linking) = if cfg!(target_os = "macos") {
		("darwin", "libasync_host_test.dylib", "-dynamiclib")
	} else {
		("linux", "libasync_host_test.so", "-shared")
	};

	let mut command = cxx_command();
	command
		.args([
			"-std=c++17",
			"-Wall",
			"-Wextra",
			"-Werror",
			"-fPIC",
			"-pthread",
		])
		.arg(linking)
		.arg("-I")
		.arg(jdk.join("include"))
		.arg("-I")
		.arg(jdk.join("include").join(platform))
		.arg(root.join("mobile/app.cpp"))
		.arg(root.join("async-host-tests/async.cpp"))
		.arg(root.join("async-host-tests/jni.cpp"))
		.arg("-o")
		.arg(directory.join(library));
	succeeds(&mut command);
}

fn build_kotlin_jar(root: &Path, directory: &Path, coroutines: &Path) -> PathBuf {
	let jar = directory.join("async.jar");
	succeeds(
		Command::new("kotlinc")
			.env("JAVA_OPTS", "-XX:ActiveProcessorCount=2 -Xmx512m")
			.arg(root.join("android/NativePlugin.kt"))
			.arg(root.join("mobile/NativeApp.kt"))
			.arg(root.join("mobile/NativeServiceOwner.kt"))
			.arg(root.join("mobile/NativeRustAsync.kt"))
			.arg(root.join("async-host-tests/JSONObject.kt"))
			.arg(root.join("async-host-tests/AsyncLifecycle.kt"))
			.arg("-cp")
			.arg(coroutines)
			.arg("-include-runtime")
			.arg("-d")
			.arg(&jar),
	);

	jar
}

fn require_or_skip_jni_tools() -> Option<(PathBuf, PathBuf)> {
	let required = std::env::var_os("LEPTOSKIT_REQUIRE_JNI_TESTS").is_some();
	let missing = |what: &str| {
		assert!(
			!required,
			"LEPTOSKIT_REQUIRE_JNI_TESTS is set, but {what} is missing"
		);
		eprintln!("skipping jni_async_lifecycle test: {what} is not installed");
	};

	let Some(jdk) = try_java_home() else {
		missing("a JDK (`javac` / `JAVA_HOME`)");

		return None;
	};

	if find_tool("java").is_none() {
		missing("`java`");

		return None;
	}

	if !has_cxx_compiler() {
		missing("a C++ compiler (`c++` / `CXX`)");

		return None;
	}

	let Some(kotlin_home) = try_tool_home("kotlinc") else {
		missing("`kotlinc`");

		return None;
	};
	let coroutines = kotlin_home.join("lib/kotlinx-coroutines-core-jvm.jar");

	if !coroutines.is_file() {
		missing("Kotlin coroutines JAR (`lib/kotlinx-coroutines-core-jvm.jar`)");

		return None;
	}

	Some((jdk, coroutines))
}

#[test]
fn jni_async_callbacks_release_cancelled_capacity_after_cleanup() {
	let Some((jdk, coroutines)) = require_or_skip_jni_tools() else {
		return;
	};
	let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
	let unique = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap()
		.as_nanos();
	let directory = std::env::temp_dir().join(format!(
		"leptoskit-jni-async-{}-{unique}",
		std::process::id()
	));
	std::fs::create_dir(&directory).unwrap();
	build_native_library(&root, &directory, &jdk);
	let jar = build_kotlin_jar(&root, &directory, &coroutines);

	succeeds(
		Command::new("java")
			.args(["-Xcheck:jni", "-XX:ActiveProcessorCount=2"])
			.arg(format!("-Djava.library.path={}", directory.display()))
			.arg("-cp")
			.arg(std::env::join_paths([jar, coroutines]).unwrap())
			.arg("dev.leptoskit.mobile.AsyncLifecycleKt"),
	);
	retain_artifacts(&directory);
	std::fs::remove_dir_all(directory).unwrap();
}
