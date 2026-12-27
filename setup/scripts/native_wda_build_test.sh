#!/usr/bin/env bash
# Exercise the real WDA helper with deterministic Xcode/CoreSimulator commands.

set -euo pipefail

DEVICE="D9DC1465-992F-41FE-A718-70CD3A9EFF23"
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"

if [[ -n "${WDA_BUILD_SCRIPT:-}" ]]; then
	WDA_SCRIPT="$(cd -- "$(dirname -- "$WDA_BUILD_SCRIPT")" && pwd -P)/$(basename -- "$WDA_BUILD_SCRIPT")"
else
	WDA_SCRIPT="$SCRIPT_DIR/native_wda_build.sh"
fi

CASE_ROOT=""
CASE_RC=0
CASE_STDOUT=""
CASE_STDERR=""
CASE_STATE=""

cleanup_case() {
	if [[ -n "$CASE_ROOT" && -d "$CASE_ROOT" ]]; then
		rm -rf -- "$CASE_ROOT"
		CASE_ROOT=""
	fi
}
trap cleanup_case EXIT

run_with_timeout() {
	local seconds="$1"
	shift

	if command -v timeout >/dev/null 2>&1; then
		timeout "$seconds" "$@"
	elif command -v gtimeout >/dev/null 2>&1; then
		gtimeout "$seconds" "$@"
	else
		"$@"
	fi
}

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

write_mock_xcrun() {
	cat >"$1" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "${1:-}" == "simctl" && "${2:-}" == "list" && "${3:-}" == "devices" ]]; then
	jq -nc --arg udid "$TEST_DEVICE" '{"devices": {"runtime-ios": [{"udid": $udid}]}}'
elif [[ "${1:-}" == "simctl" && "${2:-}" == "list" && "${3:-}" == "runtimes" ]]; then
	jq -nc '{"runtimes": [{"identifier": "runtime-ios", "version": "26.5"}]}'
else
	echo "unexpected xcrun command: $*" >&2
	exit 1
fi
EOF
}

write_mock_xcodebuild() {
	cat >"$1" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
state_file="$TEST_STATE"
scenario="$TEST_SCENARIO"
device="$TEST_DEVICE"

if [[ ! -f "$state_file" ]]; then
	printf '{"probes":0,"builds":[]}\n' >"$state_file"
fi

if [[ $# -eq 1 && "$1" == "-version" ]]; then
	echo "Xcode 26.6"
	exit 0
fi

has_showdestinations=0
for arg in "$@"; do
	if [[ "$arg" == "-showdestinations" ]]; then
		has_showdestinations=1
		break
	fi
done

if [[ "$has_showdestinations" -eq 1 ]]; then
	tmp="$(mktemp "${state_file}.XXXXXX")"
	jq -c '.probes += 1' "$state_file" >"$tmp"
	mv "$tmp" "$state_file"
	if [[ "$scenario" == "diagnostic" ]]; then
		echo "error: could not resolve id:${device}, for this scheme"
	else
		usable="Available destinations for"
		unusable="Ineligible destinations for"
		if [[ "$scenario" == xcode-27.2-* ]]; then
			usable="Destinations compatible with"
			unusable="Destinations incompatible with"
		fi
		echo "	$usable the \"WebDriverAgentRunner\" scheme:"
		if [[ "$scenario" == *ineligible* ]]; then
			echo "		{ platform:iOS Simulator, id:placeholder, name:Any iOS Simulator Device }"
			echo "	$unusable the \"WebDriverAgentRunner\" scheme:"
		fi
		platform="iOS Simulator"
		if [[ "$scenario" == "mac" ]]; then
			platform="macOS"
		fi
		identifier="$device"
		if [[ "$scenario" == "prefix" ]]; then
			identifier="${device}-other"
		fi
		error_suffix=""
		if [[ "$scenario" == "ineligible" ]]; then
			error_suffix=", error:Runtime not ready"
		fi
		echo "		{ platform:${platform}, arch:arm64, id:${identifier}, name:CI${error_suffix} }"
	fi
	exit 0
fi

if [[ "${1:-}" == "build-for-testing" ]]; then
	tmp="$(mktemp "${state_file}.XXXXXX")"
	jq -c --argjson args "$(jq -nc '$ARGS.positional' --args -- "$@")" '.builds += [$args]' "$state_file" >"$tmp"
	mv "$tmp" "$state_file"
	build_count="$(jq -r '.builds | length' "$state_file")"
	if [[ "$scenario" == "compile" ]]; then
		echo "error: undefined symbols for architecture arm64"
		exit 65
	fi
	if [[ "$scenario" == "persistent" ]] || [[ "$scenario" == "transient" && "$build_count" == "1" ]]; then
		echo "xcodebuild: error: Unable to find a device matching the provided destination specifier:"
		exit 70
	fi
	echo "** TEST BUILD SUCCEEDED **"
	exit 0
fi

echo "unexpected xcodebuild command: $*" >&2
exit 1
EOF
}

write_mock_tools() {
	local tools="$1"

	write_mock_xcrun "$tools/xcrun"
	write_mock_xcodebuild "$tools/xcodebuild"
	cat >"$tools/sleep" <<'EOF'
#!/bin/sh
exit 0
EOF

	chmod +x "$tools/xcrun" "$tools/xcodebuild" "$tools/sleep"
}

run_case() {
	local scenario="$1"
	local timeout_val="${2:-0}"

	cleanup_case
	CASE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/wda-readiness-XXXXXX")"
	local project="$CASE_ROOT/setup/native-ui/node_modules/appium-xcuitest-driver/node_modules/appium-webdriveragent/WebDriverAgent.xcodeproj"
	mkdir -p "$project" "$CASE_ROOT/bin"
	write_mock_tools "$CASE_ROOT/bin"

	CASE_STATE="$CASE_ROOT/state.json"
	local out_file="$CASE_ROOT/stdout.txt"
	local err_file="$CASE_ROOT/stderr.txt"

	CASE_RC=0
	(
		cd "$CASE_ROOT"
		PATH="$CASE_ROOT/bin:$PATH" \
			TEST_DEVICE="$DEVICE" \
			TEST_STATE="$CASE_STATE" \
			TEST_SCENARIO="$scenario" \
			NATIVE_WDA_DESTINATION_TIMEOUT="$timeout_val" \
			run_with_timeout 5 bash "$WDA_SCRIPT" "$DEVICE" "$CASE_ROOT/derived data" \
			>"$out_file" 2>"$err_file"
	) || CASE_RC=$?

	CASE_STDOUT="$(cat "$out_file")"
	CASE_STDERR="$(cat "$err_file")"
}

assert_eq() {
	local actual="$1"
	local expected="$2"
	local label="$3"
	if [[ "$actual" != "$expected" ]]; then
		fail "${label}: expected '${expected}', got '${actual}'"
	fi
}

assert_ne() {
	local actual="$1"
	local unexpected="$2"
	local label="$3"
	if [[ "$actual" == "$unexpected" ]]; then
		fail "${label}: did not expect '${unexpected}'"
	fi
}

test_available_simulator_preserves_build_arguments() {
	run_case "ready" 0
	assert_eq "$CASE_RC" "0" "ready exit (${CASE_STDERR})"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "1" "ready build count"
	jq -e --arg id "id=$DEVICE" '
		.builds[0] as $a
		| ($a | index("-destination")) as $i
		| $i != null
		and $a[$i + 1] == $id
		and ($a | index("IPHONEOS_DEPLOYMENT_TARGET=26.5")) != null
		and ($a | index("COMPILER_INDEX_STORE_ENABLE=NO")) != null
	' "$CASE_STATE" >/dev/null || fail "ready build args mismatch: $(cat "$CASE_STATE")"
}

test_ineligible_udid_never_starts_a_build() {
	run_case "ineligible" 0
	assert_ne "$CASE_RC" "0" "ineligible should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "0" "ineligible build count"
}

test_xcode_27_2_wording_is_understood() {
	run_case "xcode-27.2-ready" 0
	assert_eq "$CASE_RC" "0" "Xcode 27.2 exit (${CASE_STDERR})"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "1" "Xcode 27.2 build count"

	# No error text on the device, so only the heading rules it out.
	run_case "xcode-27.2-ineligible" 0
	assert_ne "$CASE_RC" "0" "Xcode 27.2 ineligible should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "0" "Xcode 27.2 ineligible build count"
}

test_mac_destination_never_starts_a_simulator_build() {
	run_case "mac" 0
	assert_ne "$CASE_RC" "0" "mac should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "0" "mac build count"
}

test_diagnostic_mention_is_not_a_destination() {
	run_case "diagnostic" 0
	assert_ne "$CASE_RC" "0" "diagnostic should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "0" "diagnostic build count"
}

test_udid_prefix_does_not_match_another_device() {
	run_case "prefix" 0
	assert_ne "$CASE_RC" "0" "prefix should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "0" "prefix build count"
}

test_destination_lost_after_readiness_is_rechecked() {
	run_case "transient" 10
	assert_eq "$CASE_RC" "0" "transient exit (${CASE_STDOUT}${CASE_STDERR})"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "2" "transient build count"
	assert_eq "$(jq -r '.probes' "$CASE_STATE")" "2" "transient probe count"
}

test_persistent_destination_failure_obeys_deadline() {
	run_case "persistent" 0
	assert_ne "$CASE_RC" "0" "persistent should fail"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "1" "persistent build count"

	if [[ "$CASE_STDERR" != *"could not use simulator"* ]]; then
		fail "persistent stderr missing 'could not use simulator': $CASE_STDERR"
	fi
}

test_compiler_failure_is_not_retried() {
	run_case "compile" 10
	assert_eq "$CASE_RC" "65" "compile exit"
	assert_eq "$(jq -r '.builds | length' "$CASE_STATE")" "1" "compile build count"
	assert_eq "$(jq -r '.probes' "$CASE_STATE")" "1" "compile probe count"
}

main() {
	local test_fn

	for test_fn in \
		test_available_simulator_preserves_build_arguments \
		test_ineligible_udid_never_starts_a_build \
		test_xcode_27_2_wording_is_understood \
		test_mac_destination_never_starts_a_simulator_build \
		test_diagnostic_mention_is_not_a_destination \
		test_udid_prefix_does_not_match_another_device \
		test_destination_lost_after_readiness_is_rechecked \
		test_persistent_destination_failure_obeys_deadline \
		test_compiler_failure_is_not_retried; do
		"$test_fn"
		echo "PASS $test_fn"
	done
}

main "$@"
