#!/usr/bin/env bash
# Checks notifications on Apple platforms, on a Mac with Xcode:
#
#   notifications_apple_check.sh swift
#       runs the notifications plugin's Swift tests.
#   notifications_apple_check.sh simulator
#       pushes to an app on an iOS simulator with `simctl push` while it is
#       open, in the background, and closed, and taps each notification.
#   notifications_apple_check.sh real-push <bundle id>
#       starts the app on a simulator, prints the device token Apple gives it,
#       closes it, and waits for one push through Apple. It says when the push
#       arrives and what tapping it opened, with screenshots.
#   notifications_apple_check.sh sender <file>
#       builds the program that sends that push, to copy to another Mac.
#   notifications_apple_check.sh
#       runs `swift` and `simulator`, then `real-push` if it can send by itself.
#
# `real-push` never needs the Apple key, so the key can stay on another Mac:
# send from there with the program `sender` builds, which needs nothing else.
# To send from this Mac by itself, name the files that hold the key and its ids:
#
#   APNS_KEY_FILE      the .p8 key
#   APNS_KEY_ID_FILE   its Key ID
#   APNS_TEAM_ID_FILE  the Team ID
#   APNS_TOPIC         the bundle id, when `real-push` isn't given one
#
# The bundle id must be one that team registered with Push Notifications. A
# simulator gets a real token only on an Apple silicon Mac with a network,
# running macOS 13 or later; its environment is always the sandbox.
#
# The simulator parts make a simulator of their own and delete it afterwards.
# They need the `wasm32-unknown-unknown` and `aarch64-apple-ios-sim` Rust
# targets. Everything runs in or out of `devenv shell`.
set -euo pipefail

part="${1:-all}"
argument="${2:-}"

usage() {
	echo "usage: $0 [swift | simulator | real-push <bundle id> | sender <file>]" >&2
	exit 2
}

case "$part" in
swift | simulator | all) ;;
real-push)
	argument="${argument:-${APNS_TOPIC:-}}"
	[ -n "$argument" ] || usage
	;;
sender)
	[ -n "$argument" ] || usage
	# Before leaving the caller's directory.
	argument="$(cd "$(dirname "$argument")" && pwd)/$(basename "$argument")"
	;;
*) usage ;;
esac

if [ "$(uname -s)" != Darwin ]; then
	echo "this check needs a Mac with Xcode" >&2
	exit 1
fi

cd "$(dirname "${BASH_SOURCE[0]}")/../.."

# The plugin's Swift tests link the Rust C ABI, so the bridge library is built
# first. The last build compiles the same package for the simulator.
swift_tests() {
	local plugin=crates/leptoskit_plugin_notifications

	cargo build --locked --package leptoskit_bridge_ffi --features async-host
	swift test --package-path "$plugin" -Xlinker -L -Xlinker "$PWD/target/debug"
	swift build --package-path "$plugin" \
		--triple arm64-apple-ios17.0-simulator \
		--sdk "$(xcrun --sdk iphonesimulator --show-sdk-path)"
	echo "PASS: the notifications plugin's Swift tests"
}

build_sender() {
	cargo build --locked --package leptoskit_notifications --features service --example send_apple_push
}

# A new directory for the app, the logs, and the test results. macOS's `mktemp`
# ignores `TMPDIR` unless the path names it.
new_output() {
	echo "$(mktemp -d "${TMPDIR:-/tmp}/notifications-check.XXXXXX")/notifications"
}

# Runs the app on a simulator, with its output in $1 and any further options.
on_a_simulator() {
	local output="$1"
	shift

	target/debug/examples/notifications_ios \
		--cli target/debug/leptoskit \
		--sender target/debug/examples/send_apple_push \
		--output "$output" "$@"
}

build_simulator_check() {
	cargo build --locked --package leptoskit_cli --bin leptoskit --example notifications_ios
	build_sender
}

can_send() {
	[ -n "${APNS_KEY_FILE:-}" ] && [ -n "${APNS_KEY_ID_FILE:-}" ] && [ -n "${APNS_TEAM_ID_FILE:-}" ]
}

real_push() {
	local topic="$1" output runner
	output="$(new_output)"
	build_simulator_check

	if ! can_send; then
		on_a_simulator "$output" --real-push --bundle-id "$topic"
		return
	fi

	on_a_simulator "$output" --real-push --bundle-id "$topic" &
	runner=$!

	# The app is closed and waiting once its token is there.
	until [ -s "$output/device-token" ]; do
		if ! kill -0 "$runner" 2>/dev/null; then
			wait "$runner"
			return
		fi

		sleep 1
	done

	# A refused push never arrives, so stop the UI test. The runner then deletes
	# its simulator.
	if ! target/debug/examples/send_apple_push apple \
		--token "$(cat "$output/device-token")" \
		--topic "$topic" \
		--environment sandbox \
		--key-file "$APNS_KEY_FILE" \
		--key-id-file "$APNS_KEY_ID_FILE" \
		--team-id-file "$APNS_TEAM_ID_FILE"; then
		pkill -TERM -f "xcodebuild .*$output" || true
		wait "$runner" || true
		return 1
	fi

	wait "$runner"
}

# A program with no debug information that links only what macOS itself has, so
# it runs on a Mac without Rust or Nix.
sender() {
	local built=target/debug/examples/send_apple_push foreign

	export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-14.0}" CARGO_PROFILE_DEV_DEBUG=0
	build_sender
	foreign="$(otool -L "$built" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib|/System)/' || true)"

	if [ -n "$foreign" ]; then
		echo "the program needs libraries another Mac won't have; build it outside the Nix shell:" >&2
		echo "$foreign" >&2
		exit 1
	fi

	cp "$built" "$argument"
	echo "Built $argument"
}

case "$part" in
swift) swift_tests ;;
simulator)
	build_simulator_check
	on_a_simulator "$(new_output)"
	;;
real-push) real_push "$argument" ;;
sender) sender ;;
all)
	swift_tests
	build_simulator_check
	on_a_simulator "$(new_output)"

	if can_send && [ -n "${APNS_TOPIC:-}" ]; then
		real_push "$APNS_TOPIC"
	else
		echo "SKIPPED: a real push through Apple. The top of $0 says how to run it," \
			"with the key on this Mac or on another."
	fi
	;;
esac
