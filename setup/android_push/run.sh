#!/usr/bin/env bash
# Checks that Google Play services still delivers pushes with no Firebase
# project: on Linux with KVM, or an Apple silicon Mac. Needs a JDK 17 or
# later, Rust, and an Android SDK with its command-line tools in
# ANDROID_HOME. No account, and no keys but the ones it makes and forgets.
#
#   setup/android_push/run.sh                 # starts an emulator
#   SERIAL=<adb serial> setup/android_push/run.sh
#
# Results land in $OUT (setup/android_push/out): summary.md, a picture of
# what broke, and the app's log with addresses and keys taken out.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${OUT:-$here/out}"
sdk="${ANDROID_HOME:?set ANDROID_HOME to your Android SDK}"
export PATH="$sdk/platform-tools:$PATH"
# Older avdmanagers (16.0) follow XDG_CONFIG_HOME, which the emulator doesn't.
export ANDROID_AVD_HOME="${ANDROID_AVD_HOME:-$HOME/.android/avd}"
case "$(uname -m)" in arm64 | aarch64) abi=arm64-v8a ;; *) abi=x86_64 ;; esac
image="${IMAGE:-system-images;android-37.0;google_apis_playstore;$abi}"
mkdir -p "$out" "$ANDROID_AVD_HOME"

# The generated apps' own Gradle wrapper, rather than a second copy of it.
wrapper="$root/crates/leptoskit_cli/src/native/templates/gradle"
mkdir -p "$here/app/gradle/wrapper"
cp "$wrapper/gradlew" "$here/app/gradlew"
cp "$wrapper"/gradle-wrapper.* "$here/app/gradle/wrapper/"
chmod +x "$here/app/gradlew"

if [ -z "${SERIAL:-}" ]; then
	echo no | "$sdk/cmdline-tools/latest/bin/avdmanager" create avd --force -n leptoskit-push -k "$image" -d pixel_6 >/dev/null
	SERIAL=emulator-5584
	"$sdk/emulator/emulator" -avd leptoskit-push -port 5584 -no-window -no-audio -no-boot-anim -no-snapshot \
		-gpu swiftshader_indirect -memory 4096 >"$out/emulator.log" 2>&1 &
	emulator=$!
	trap 'adb -s "$SERIAL" emu kill >/dev/null 2>&1 || true; wait "$emulator" 2>/dev/null || true' EXIT
fi

(cd "$here/app" && ./gradlew --no-daemon -q assembleDebug) &
apk=$!
(cd "$root" && cargo build --locked -p android_push) &
driver=$!
wait "$apk"
wait "$driver"

if ! bash "$root/setup/scripts/android_settle.sh" "$SERIAL"; then
	echo "The phone never finished starting, so nothing was learned about Google." >&2
	exit 2
fi

"$root/target/debug/android_push" "$SERIAL" "$here/app/build/outputs/apk/debug/pushcheck-debug.apk" "$out"
