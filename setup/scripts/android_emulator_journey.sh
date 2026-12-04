#!/usr/bin/env bash
# Drives the Android main-verification journey on a booted emulator: wait for
# the device to settle, run the platform probe, then run the mobile code push
# journey against it.
#
# It lives in a file because reactivecircus/android-emulator-runner runs every
# line of its `script:` input in a separate `sh -c`. A multi-line block there
# loses `set -e` and its exports between lines, and a trailing backslash asks
# the next line to be a new argument to the previous command.
set -euo pipefail

for variable in ANDROID_HOME NDK_VERSION RUNNER_TEMP; do
	if [ -z "${!variable:-}" ]; then
		echo "the Android emulator journey requires $variable" >&2
		exit 1
	fi
done

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

export ANDROID_NDK_HOME="${ANDROID_HOME}/ndk/${NDK_VERSION}"
bash setup/scripts/android_settle.sh emulator-5554
ANDROID_TARGET=x86_64-linux-android bash setup/scripts/android_probe_run.sh
cargo run --locked -p leptoskit_cli --example mobile_codepush -- \
	--platform android \
	--android-target android-x86_64 \
	--device emulator-5554 \
	--sdk-path . \
	--cli target/debug/leptoskit \
	--output "$RUNNER_TEMP/mobile-codepush-android"
