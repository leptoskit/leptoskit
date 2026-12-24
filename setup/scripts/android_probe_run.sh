#!/usr/bin/env bash
# Builds the platform probe for Android (aarch64 by default, or ANDROID_TARGET),
# pushes it to the first ready device/emulator, and runs it. Exits non-zero when
# any probe fails on device.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

# Re-exec in a clean environment: the devenv shell's nix CC/CXX wrappers
# mis-link Android builds the same way they do iOS simulator builds.
if [ -z "${LEPTOSKIT_CLEAN_BUILD_ENV:-}" ]; then
	cargo_path="$(type -P cargo)" || {
		echo "Android probe requires cargo on PATH" >&2
		exit 1
	}
	rustc_path="$(type -P "${RUSTC:-rustc}")" || {
		echo "Android probe requires rustc" >&2
		exit 1
	}
	cargo_path="$(cd "$(dirname "$cargo_path")" && pwd)/$(basename "$cargo_path")"
	rustc_path="$(cd "$(dirname "$rustc_path")" && pwd)/$(basename "$rustc_path")"
	clean_env=(
		LEPTOSKIT_CLEAN_BUILD_ENV=1
		HOME="$HOME"
		USER="${USER:-$(id -un)}"
		TERM="${TERM:-dumb}"
		ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
		PATH="$(dirname "$cargo_path"):$(dirname "$rustc_path"):/usr/bin:/bin:/usr/sbin:/sbin"
		LEPTOSKIT_PROBE_CARGO="$cargo_path"
		RUSTC="$rustc_path"
	)

	for variable in \
		ANDROID_NDK_HOME ANDROID_NDK_VERSION ANDROID_TARGET \
		CARGO_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN CARGO_NET_RETRY CARGO_BUILD_JOBS; do
		if [ -n "${!variable:-}" ]; then
			clean_env+=("$variable=${!variable}")
		fi
	done

	exec env -i "${clean_env[@]}" /bin/bash "${BASH_SOURCE[0]}"
fi

target="${ANDROID_TARGET:-aarch64-linux-android}"
case "$target" in
aarch64-linux-android)
	linker_var="CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"
	clang_bin="aarch64-linux-android24-clang"
	;;
x86_64-linux-android)
	linker_var="CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER"
	clang_bin="x86_64-linux-android24-clang"
	;;
*)
	echo "unsupported ANDROID_TARGET: $target (expected aarch64-linux-android or x86_64-linux-android)" >&2
	exit 2
	;;
esac

target_libdir="$("$RUSTC" --print target-libdir --target "$target")"

if ! compgen -G "$target_libdir/libcore-*.rlib" >/dev/null; then
	echo "Android probe requires the installed $target Rust target" >&2
	exit 1
fi

# ANDROID_NDK_HOME is the NDK itself (the directory holding `toolchains/`), by
# the convention the Android Gradle plugin and cargo-ndk share. Without it, the
# NDK is picked from the SDK's side-by-side `ndk/` directory: the version
# ANDROID_NDK_VERSION names, or else the newest installed.
if [ -n "${ANDROID_NDK_HOME:-}" ]; then
	ndk="$ANDROID_NDK_HOME"
else
	ndk_versions="${ANDROID_HOME:-$HOME/Library/Android/sdk}/ndk"
	ndk_version="${ANDROID_NDK_VERSION:-$(ls "$ndk_versions" | sort -V | tail -1)}"
	ndk="$ndk_versions/$ndk_version"
fi

if [ ! -d "$ndk/toolchains/llvm/prebuilt" ]; then
	echo "no Android NDK at $ndk; set ANDROID_NDK_HOME to the NDK directory" >&2
	exit 1
fi
prebuilt="$(ls "$ndk/toolchains/llvm/prebuilt" | head -1)"
export "$linker_var=$ndk/toolchains/llvm/prebuilt/$prebuilt/bin/$clang_bin"

"$LEPTOSKIT_PROBE_CARGO" build --locked --release --package platform_probe --target "$target"

adb="${ANDROID_HOME:-$HOME/Library/Android/sdk}/platform-tools/adb"
serial="$("$adb" devices | awk 'NR>1 && $2=="device" {print $1; exit}')"
if [ -z "$serial" ]; then
	echo "no Android device or emulator is ready" >&2
	exit 1
fi

"$adb" -s "$serial" push "target/$target/release/platform_probe" /data/local/tmp/platform_probe >/dev/null
"$adb" -s "$serial" shell chmod +x /data/local/tmp/platform_probe
exec "$adb" -s "$serial" shell /data/local/tmp/platform_probe
