#!/usr/bin/env bash
# Host-JVM JNI smoke from .github/workflows/main-verification.yml
# (the kotlinc/java step). JAVA_HOME must be the pinned Temurin JDK.
# This script does not start an emulator and does not add Robolectric.
set -euo pipefail

if [[ -z "${JAVA_HOME:-}" || ! -x "${JAVA_HOME}/bin/java" ]]; then
	echo "JAVA_HOME must point at the pinned Temurin JDK" >&2
	exit 2
fi
if [[ -n "${KOTLIN_HOME:-}" && -x "${KOTLIN_HOME}/bin/kotlinc" ]]; then
	export PATH="${KOTLIN_HOME}/bin:${PATH}"
fi
export PATH="${JAVA_HOME}/bin:${PATH}"

root="$(cd "$(dirname "$0")/../../.." && pwd)"
cd "$root"

if ! command -v kotlinc >/dev/null 2>&1; then
	echo "kotlinc is not on PATH. Install the pinned compiler: runtimes install kotlin" >&2
	exit 2
fi
if ! command -v g++ >/dev/null 2>&1; then
	echo "g++ is not on PATH" >&2
	exit 2
fi
# cc-rs and the ignored JNI test invoke $CXX. On this image `c++` is clang
# and does not see the libstdc++ headers. g++ does.
export CXX="$(command -v g++)"
export CC="$(command -v gcc)"

cargo test --locked --package leptoskit_bridge_ffi --features async-host \
	--test jni_async_lifecycle -- --ignored
cargo build --locked --package leptoskit_bridge_ffi
mkdir -p target/plugin-jni
task_jdk="${JAVA_HOME}"
g++ -std=c++20 -Wall -Wextra -Werror -fPIC \
	-I "$task_jdk/include" -I "$task_jdk/include/linux" \
	crates/leptoskit_bridge_ffi/android/bridge.cpp \
	target/debug/libleptoskit_bridge_ffi.a \
	-shared -ldl -lpthread -lm -o target/plugin-jni/libleptoskit_bridge_jni.so
kotlinc crates/leptoskit_bridge_ffi/android/NativePlugin.kt \
	crates/leptoskit_bridge_ffi/android-tests/BridgeSmoke.kt \
	-include-runtime -d target/plugin-jni/smoke.jar
java -Djava.library.path=target/plugin-jni -jar target/plugin-jni/smoke.jar
