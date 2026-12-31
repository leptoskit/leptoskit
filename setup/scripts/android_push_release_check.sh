#!/usr/bin/env bash
# Builds the minified release of an app generated with push on and no Firebase
# settings, and checks on a device that R8 left what a push needs:
#
#   android_push_release_check.sh <adb serial> <generated project>
#
# - the receiver Google Play services wakes runs when it is woken, and an
#   ordinary sender can't wake it;
# - the app starts, and its notifications plugin with it.
#
# The device must be an emulator that allows `adb root`: root stands in for
# Play services, which alone holds the permission a sender needs. The release
# is signed with a key made for the run and forgotten.
set -euo pipefail

device="${1:?adb serial}"
project="${2:?generated project}"
sdk="${ANDROID_HOME:?set ANDROID_HOME to your Android SDK}"
receiver=dev.leptoskit.plugins.notifications.WebPushReceiver
event=com.google.android.c2dm.intent.RECEIVE
channel=leptoskit.notifications.default
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fail() {
	echo "FAILED: $*" >&2
	adb -s "$device" logcat -d -b crash >&2 || true
	exit 1
}

keytool -genkeypair -keystore "$work/throwaway.keystore" -storepass throwaway -keypass throwaway -alias throwaway \
	-dname 'CN=leptoskit check' -keyalg RSA -validity 2 -noprompt 2>/dev/null

(
	cd "$project/android"
	LEPTOSKIT_ANDROID_KEYSTORE="$work/throwaway.keystore" \
		LEPTOSKIT_ANDROID_KEYSTORE_PASSWORD=throwaway \
		LEPTOSKIT_ANDROID_KEY_ALIAS=throwaway \
		LEPTOSKIT_ANDROID_KEY_PASSWORD=throwaway \
		./gradlew --no-daemon --console=plain assembleRelease
)

outputs="$project/android/app/build/outputs"
apk="$outputs/apk/release/app-release.apk"
grep -q "^$receiver -> $receiver:" "$outputs/mapping/release/mapping.txt" || fail "R8 renamed or removed $receiver"
echo "ok: R8 kept $receiver by name"

aapt2="$(find "$sdk/build-tools" -name aapt2 | sort -V | tail -n 1)"
package="$("$aapt2" dump packagename "$apk")"
adb -s "$device" uninstall "$package" >/dev/null 2>&1 || true
adb -s "$device" install "$apk"
adb -s "$device" logcat -b crash -c

# The receiver answers an ordered broadcast with -1 before it looks at what is
# in it, so -1 says it ran and 0 that nothing did.
wake() {
	adb -s "$device" shell am broadcast --include-stopped-packages -a "$event" -n "$package/$receiver" 2>&1 | tr -d '\r'
}

answer="$(wake)"
echo "$answer"
grep -q 'result=-1' <<<"$answer" && fail "a sender without Google's permission woke the receiver"
echo "ok: the shell, which lacks Google's permission, can't wake the receiver"

adb -s "$device" root
adb -s "$device" wait-for-device
[ "$(adb -s "$device" shell id -u | tr -d '\r')" = 0 ] || fail "the device doesn't allow adb root"

answer="$(wake)"
echo "$answer"
grep -q 'result=-1' <<<"$answer" || fail "the receiver didn't run when it was woken"
echo "ok: woken with the app closed, the minified receiver ran"

# The plugin makes the default channel when the app starts it, so the channel
# says the minified app got that far.
adb -s "$device" shell monkey -p "$package" -c android.intent.category.LAUNCHER 1 >/dev/null
deadline=$((SECONDS + 60))

until adb -s "$device" shell dumpsys notification | grep -qF "$channel"; do
	[ "$SECONDS" -lt "$deadline" ] || fail "the app never made the channel $channel"
	sleep 2
done

[ -n "$(adb -s "$device" shell pidof "$package")" ] || fail "the app stopped"
crashes="$(adb -s "$device" logcat -d -b crash)"
grep -qF "$package" <<<"$crashes" && fail "the app crashed"
echo "ok: the minified app started, and its notifications plugin made $channel"
