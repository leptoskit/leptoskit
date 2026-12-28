#!/usr/bin/env bash
# Exercise the real acceptance wrapper with controlled executable boundaries.

set -euo pipefail

REPO="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="$REPO/setup/scripts/project-acceptance.sh"
BASH_BIN="$(command -v bash)"
JQ_BIN="$(command -v jq)"
DIRNAME_BIN="$(command -v dirname)"
MKDIR_BIN="$(command -v mkdir)"
REQUIRED_TOOLS=(cargo rustc node wasm-opt sqlite3 jq)

SCRATCH=""
LAST_RC=0
LAST_STDERR=""

cleanup() {
	if [[ -n "$SCRATCH" && -d "$SCRATCH" ]]; then
		rm -rf -- "$SCRATCH"
		SCRATCH=""
	fi
}
trap cleanup EXIT

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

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

write_fake_tool() {
	local target="$1"
	cat >"$target" <<EOF
#!${BASH_BIN}
set -euo pipefail
name="\${0##*/}"
if [[ "\$name" == "rustc" ]]; then
	printf '%s\n' "\$TEST_TARGET_LIBDIR"
	exit 0
elif [[ "\$name" == "node" ]]; then
	exit "\${TEST_NODE_FAILURE:-0}"
elif [[ "\$name" == "sqlite3" ]]; then
	exit "\${TEST_SQLITE_FAILURE:-0}"
elif [[ "\$name" == "cargo" && "\${1:-}" == "nextest" && "\${2:-}" == "--version" ]]; then
	exit "\${TEST_NEXTEST_FAILURE:-0}"
elif [[ "\$name" == "cargo" ]]; then
	log="\$TEST_CALLS"
	if [[ ! -f "\$log" ]]; then
		printf '[]\n' >"\$log"
	fi
	entry="\$("${JQ_BIN}" -nc \\
		--arg req "\${LEPTOSKIT_REQUIRE_SDK_TOOLCHAINS:-}" \\
		--arg tgt "\${LEPTOSKIT_E2E_TARGET_DIR:-}" \\
		--arg jobs "\${CARGO_BUILD_JOBS:-}" \\
		'{args: \$ARGS.positional, required: \$req, target: \$tgt, jobs: \$jobs}' \\
		--args -- "\$@")"
	updated="\$("${JQ_BIN}" -c --argjson e "\$entry" '. + [\$e]' "\$log")"
	printf '%s\n' "\$updated" >"\$log"
	count="\$("${JQ_BIN}" -r 'length' "\$log")"
	missing="\${TEST_MISSING_SELECTOR:-}"
	if [[ -n "\$missing" ]]; then
		has_sel=0
		has_nofail=0
		for a in "\$@"; do
			[[ "\$a" == "test(=\${missing})" ]] && has_sel=1
			[[ "\$a" == "--no-tests=fail" ]] && has_nofail=1
		done
		if [[ "\$has_sel" -eq 1 ]]; then
			if [[ "\$has_nofail" -eq 1 ]]; then
				exit 4
			fi
			exit 0
		fi
	fi
	if [[ "\${TEST_FAIL_CALL:-0}" == "\$count" ]]; then
		exit 37
	fi
	exit 0
fi
exit 0
EOF
	chmod +x "$target"
}

setup_case() {
	cleanup
	SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/lk-project-gate-XXXXXX")"
	BIN_DIR="$SCRATCH/bin"
	mkdir -p "$BIN_DIR"

	local tool

	for tool in "${REQUIRED_TOOLS[@]}"; do
		write_fake_tool "$BIN_DIR/$tool"
	done
	ln -s "$DIRNAME_BIN" "$BIN_DIR/dirname"
	ln -s "$MKDIR_BIN" "$BIN_DIR/mkdir"

	LIBDIR="$SCRATCH/wasm std"
	mkdir -p "$LIBDIR"
	: >"$LIBDIR/libstd-fixture.rlib"
	LOG_FILE="$SCRATCH/calls.json"
}

run_gate() {
	local out_file="$SCRATCH/out.txt"
	local err_file="$SCRATCH/err.txt"
	LAST_RC=0
	run_with_timeout 15 env \
		PATH="$BIN_DIR" \
		TEST_TARGET_LIBDIR="$LIBDIR" \
		TEST_CALLS="$LOG_FILE" \
		CARGO_TARGET_DIR="$SCRATCH/parent target" \
		LEPTOSKIT_E2E_TARGET_DIR="$SCRATCH/generated target" \
		LEPTOSKIT_REQUIRE_SDK_TOOLCHAINS="0" \
		CARGO_BUILD_JOBS="2" \
		${@+"$@"} \
		"$BASH_BIN" "$SCRIPT" >"$out_file" 2>"$err_file" || LAST_RC=$?
	LAST_STDERR="$(cat "$err_file")"
}

call_count() {
	if [[ -f "$LOG_FILE" ]]; then
		"$JQ_BIN" -r 'length' "$LOG_FILE"
	else
		echo 0
	fi
}

test_each_missing_tool_fails_before_running_a_journey() {
	local tool

	for tool in "${REQUIRED_TOOLS[@]}"; do
		setup_case
		rm -f "$BIN_DIR/$tool"
		run_gate

		if [[ "$LAST_RC" -eq 0 ]]; then
			fail "missing ${tool} unexpectedly succeeded"
		fi

		if [[ "$LAST_STDERR" != *"requires ${tool}"* ]]; then
			fail "missing ${tool} stderr mismatch: ${LAST_STDERR}"
		fi

		if [[ "$(call_count)" != "0" ]]; then
			fail "missing ${tool} ran cargo calls"
		fi
	done
	echo "PASS test_each_missing_tool_fails_before_running_a_journey"
}

test_unusable_nextest_or_node_or_sqlite_fails_before_builds() {
	local setting

	for setting in TEST_NEXTEST_FAILURE TEST_NODE_FAILURE TEST_SQLITE_FAILURE; do
		setup_case
		run_gate "${setting}=12"

		if [[ "$LAST_RC" -ne 12 ]]; then
			fail "${setting}: expected rc 12, got ${LAST_RC} (${LAST_STDERR})"
		fi

		if [[ "$(call_count)" != "0" ]]; then
			fail "${setting}: ran cargo calls"
		fi
	done
	echo "PASS test_unusable_nextest_or_node_or_sqlite_fails_before_builds"
}

test_missing_wasm_standard_library_fails_before_builds() {
	setup_case
	rm -f "$LIBDIR/libstd-fixture.rlib"
	run_gate

	if [[ "$LAST_RC" -eq 0 ]]; then
		fail "missing wasm stdlib unexpectedly succeeded"
	fi

	if [[ "$LAST_STDERR" != *"wasm32-unknown-unknown"* ]]; then
		fail "missing wasm stdlib stderr mismatch: ${LAST_STDERR}"
	fi

	if [[ "$(call_count)" != "0" ]]; then
		fail "missing wasm stdlib ran cargo calls"
	fi
	echo "PASS test_missing_wasm_standard_library_fails_before_builds"
}

test_all_required_selectors_run_serially_with_no_optional_skips() {
	setup_case
	run_gate

	if [[ "$LAST_RC" -ne 0 ]]; then
		fail "happy path failed (${LAST_RC}): ${LAST_STDERR}"
	fi
	local expected_target
	expected_target="$(cd -- "$SCRATCH/generated target" && pwd -P)"
	# shellcheck disable=SC2016
	"$JQ_BIN" -e --arg target "$expected_target" '
		. as $calls
		| ([
			["db", "the_database_scaffold_migrates_and_serves"],
			["db", "the_auth_scaffold_signs_people_in"],
			["universal", "generated_application_shares_behavior_and_selects_platform_overrides"],
			["flavors", "a_flavor_builds_a_separate_web_app"],
			["analytics", "an_app_installs_analytics_records_an_event_and_reads_it_back"]
		]) as $expected
		| ($calls | length) == ($expected | length)
		and ([range($expected | length) | {call: $calls[.], bin: $expected[.][0], name: $expected[.][1]}]
		| all(
			.call.args as $args
			| ($args | index("--test")) as $test_index
			| ($args | index("-E")) as $selector_index
			| ($args | index("--run-ignored")) as $ignored_index
			| $test_index != null and $args[$test_index + 1] == .bin
			and $selector_index != null and $args[$selector_index + 1] == ("test(=" + .name + ")")
			and $ignored_index != null and $args[$ignored_index + 1] == "ignored-only"
			and ($args | index("--no-tests=fail")) != null
			and ($args | index("--ignore-default-filter")) != null
			and ($args | index("--test-threads=1")) != null
			and .call.required == "1"
			and .call.jobs == "2"
			and .call.target == $target
		))
	' "$LOG_FILE" >/dev/null || fail "unexpected journey calls: $(cat "$LOG_FILE")"
	echo "PASS test_all_required_selectors_run_serially_with_no_optional_skips"
}

test_failed_journey_prevents_later_journeys() {
	setup_case
	run_gate TEST_FAIL_CALL=2

	if [[ "$LAST_RC" -ne 37 ]]; then
		fail "expected rc 37, got ${LAST_RC}"
	fi

	if [[ "$(call_count)" != "2" ]]; then
		fail "expected 2 calls, got $(call_count)"
	fi
	echo "PASS test_failed_journey_prevents_later_journeys"
}

test_missing_single_selector_fails_even_if_other_cases_exist() {
	setup_case
	run_gate TEST_MISSING_SELECTOR=the_auth_scaffold_signs_people_in

	if [[ "$LAST_RC" -ne 4 ]]; then
		fail "expected rc 4, got ${LAST_RC}"
	fi

	if [[ "$(call_count)" != "2" ]]; then
		fail "expected 2 calls, got $(call_count)"
	fi
	echo "PASS test_missing_single_selector_fails_even_if_other_cases_exist"
}

test_same_target_and_symlink_alias_are_rejected_before_builds() {
	setup_case
	local parent="$SCRATCH/parent target"
	mkdir -p "$parent"
	local alias_dir="$SCRATCH/target alias"
	ln -s "$parent" "$alias_dir"

	local path

	for path in "$parent" "$alias_dir"; do
		rm -f "$LOG_FILE"
		run_gate LEPTOSKIT_E2E_TARGET_DIR="$path"
		if [[ "$LAST_RC" -eq 0 ]]; then
			fail "target collision ${path} unexpectedly succeeded"
		fi

		if [[ "$LAST_STDERR" != *"distinct"* ]]; then
			fail "target collision stderr mismatch: ${LAST_STDERR}"
		fi

		if [[ "$(call_count)" != "0" ]]; then
			fail "target collision ran cargo calls"
		fi
	done
	echo "PASS test_same_target_and_symlink_alias_are_rejected_before_builds"
}

main() {
	test_each_missing_tool_fails_before_running_a_journey
	test_unusable_nextest_or_node_or_sqlite_fails_before_builds
	test_missing_wasm_standard_library_fails_before_builds
	test_all_required_selectors_run_serially_with_no_optional_skips
	test_failed_journey_prevents_later_journeys
	test_missing_single_selector_fails_even_if_other_cases_exist
	test_same_target_and_symlink_alias_are_rejected_before_builds
}

main "$@"
