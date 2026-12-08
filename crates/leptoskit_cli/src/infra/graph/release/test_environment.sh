#!/usr/bin/env bash
# Literal environment contracts, encoding and immutable release consumption.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

test_literal_encodings_do_not_expand_specifiers_or_shell_variables() {
	local cases=(
		$'|\x1fEnvironment="VALUE="'
		$'hello world\x1fEnvironment="VALUE=hello world"'
		$'a"b\\c\x1fEnvironment="VALUE=a\\"b\\\\c"'
		$'%n %% %u\x1fEnvironment="VALUE=%%n %%%% %%u"'
		$'$HOME ${NAME} $(echo nope)\x1fEnvironment="VALUE=$HOME ${NAME} $(echo nope)"'
		$'世界 🌱\x1fEnvironment="VALUE=世界 🌱"'
		$'\'quoted\'=value\x1fEnvironment="VALUE=\'quoted\'=value"'
	)
	local entry val exp env_json actual
	for entry in "${cases[@]}"; do
		if [[ "$entry" == "|"* ]]; then
			val=""
			exp="${entry#*$'\x1f'}"
		else
			val="${entry%%$'\x1f'*}"
			exp="${entry#*$'\x1f'}"
		fi
		env_json="$(jq -nc --arg v "$val" '{VALUE: $v}')"
		proc_environment_valid "$env_json" || fail "valid value rejected (${val}): ${LK_ERR}"
		actual="$(proc_environment_line "VALUE" "$val")"
		assert_eq "$actual" "$exp" "environment_line(${val})"
	done
	echo "PASS test_literal_encodings_do_not_expand_specifiers_or_shell_variables"
}

test_legacy_simple_lines_remain_byte_identical() {
	local val actual
	for val in "127.0.0.1:9001" "/srv/app" "production" "https://one,https://two"; do
		actual="$(proc_environment_line "VALUE" "$val")"
		assert_eq "$actual" "Environment=VALUE=${val}" "simple line ${val}"
	done
	echo "PASS test_legacy_simple_lines_remain_byte_identical"
}

test_invalid_values_and_names_fail_without_value_disclosure() {
	local raw_json
	for raw_json in \
		'{"VALUE":"secret\nUser=root"}' \
		'{"VALUE":"\u0000"}' \
		'{"VALUE":"\u007f"}' \
		'{"VALUE":"\u0085"}' \
		'{"VALUE":"\ud800"}' \
		'{"VALUE":"\ufeff"}' \
		'{"VALUE":"\ufdd0"}' \
		'{"VALUE":"\udbff\udfff"}'; do
		if proc_environment_valid "$raw_json"; then
			fail "invalid value accepted: ${raw_json}"
		fi
		assert_contains "$LK_ERR" "printable Unicode" "invalid value error"
		assert_not_contains "$LK_ERR" "secret" "error leaked secret value"
	done

	local bad_json
	for bad_json in \
		'{"BAD-NAME":"x"}' \
		'{"lower":"x"}' \
		'{"1NAME":"x"}' \
		"{\"$(printf 'N%.0s' {1..129})\":\"x\"}" \
		'[]'; do
		if proc_environment_valid "$bad_json"; then
			fail "invalid env accepted: ${bad_json}"
		fi
	done
	echo "PASS test_invalid_values_and_names_fail_without_value_disclosure"
}

test_byte_and_entry_limits_are_enforced() {
	local ok_json over_val over_entries over_total
	ok_json="$(jq -nc '{VALUE: ([range(2048) | "🌱"] | join(""))}')"
	proc_environment_valid "$ok_json" || fail "2048 emoji should pass: ${LK_ERR}"

	over_val="$(jq -nc '{VALUE: ([range(2049) | "🌱"] | join(""))}')"
	over_entries="$(jq -nc '[range(129) | {key: ("V" + tostring), value: ""}] | from_entries')"
	over_total="$(jq -nc '[range(5) | {key: ("V" + tostring), value: ([range(8192) | "x"] | join(""))}] | from_entries')"

	local bad
	for bad in "$over_val" "$over_entries" "$over_total"; do
		if proc_environment_valid "$bad"; then
			fail "oversized environment was accepted"
		fi
	done
	echo "PASS test_byte_and_entry_limits_are_enforced"
}

env_request() {
	local version="$1"
	local label="$2"
	local req host op
	req="$(make_exec_request "$TEST_ROOT" "$version")"
	req="$(jq -c --arg l "$label" '.host.executables["services.compiler"].environment += {LABEL: $l, EMPTY: ""}' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$(jq -ncS --arg v "$version" --argjson h "$host" '[$v, $h]')")"
	jq -c --arg op "$op" '.operation = $op' <<<"$req"
}

test_settings_survive_port_allocation_update_and_rollback() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first second rb
	# shellcheck disable=SC2016
	first="$(env_request "v1" 'first 世界 %n $HOME')"
	second="$(env_request "v2" "second")"
	deploy_request "$first"
	deploy_request "$second"
	rb="$(jq -c '.rollback = true' <<<"$first")"
	deploy_request "$rb"

	local rel="${TEST_ROOT}/units/services.compiler/releases/v1"
	local contract
	contract="$(jq -c --arg r "$rel" '.[$r]' "${TEST_RT_DIR}/running.json")"
	# shellcheck disable=SC2016
	assert_eq "$(jq -r '.environment.LABEL' <<<"$contract")" 'first 世界 %n $HOME' "LABEL preserved"
	assert_eq "$(jq -r '.environment.EMPTY' <<<"$contract")" "" "EMPTY preserved"
	assert_eq "$(jq -r '.environment.PLAY_BIND' <<<"$contract")" "$(jq -r '.address' <<<"$contract")" "PLAY_BIND matches address"

	local unit_text
	unit_text="$(proc_unit "/srv/release" "$contract")"
	# shellcheck disable=SC2016
	assert_contains "$unit_text" 'Environment="LABEL=first 世界 %%n $HOME"' "escaped unit LABEL"
	assert_contains "$unit_text" 'Environment="EMPTY="' "escaped unit EMPTY"
	echo "PASS test_settings_survive_port_allocation_update_and_rollback"
}

test_substituted_installed_settings_cannot_activate() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req act path
	req="$(env_request "v1" "pinned")"
	machine_run "$req"
	path="${TEST_ROOT}/units/services.compiler/releases/v1/process.json"
	jq -cS '.environment.LABEL = "changed"' "$path" >"${path}.new"
	mv -f -- "${path}.new" "$path"
	chmod 600 "$path"

	act="$(jq -c '.action = "activate"' <<<"$req")"
	if machine_run "$act"; then
		fail "substituted settings unexpectedly activated"
	fi
	assert_contains "$LK_ERR" "installed process configuration differs" "substituted settings error"
	echo "PASS test_substituted_installed_settings_cannot_activate"
}

test_consumption_independently_rechecks_installed_settings() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req rel path requested
	req="$(env_request "v1" "pinned")"
	machine_run "$req"
	rel="${TEST_ROOT}/units/services.compiler/releases/v1"
	path="${rel}/process.json"
	jq -cS '.environment.LABEL = "changed"' "$path" >"${path}.new"
	mv -f -- "${path}.new" "$path"
	chmod 600 "$path"

	requested="$(jq -c '.host.executables["services.compiler"]' <<<"$req")"
	if inst_check "$rel" "$requested"; then
		fail "inst_check accepted mutated settings"
	fi
	assert_contains "$LK_ERR" "installed process configuration differs" "inst_check error"
	echo "PASS test_consumption_independently_rechecks_installed_settings"
}

test_altered_request_cannot_clean_up_prepared_settings() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req changed before_j before_run
	req="$(env_request "v1" "pinned")"
	machine_run "$req"
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_run="$(cat "${TEST_RT_DIR}/running.json")"
	changed="$(jq -c '.host.executables["services.compiler"].environment.LABEL = "changed"' <<<"$req")"

	if machine_run "$changed"; then
		fail "altered request unexpectedly succeeded"
	fi
	assert_contains "$LK_ERR" "operation context differs" "altered request error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/running.json")" "$before_run" "running processes unchanged"
	echo "PASS test_altered_request_cannot_clean_up_prepared_settings"
}

test_literal_encodings_do_not_expand_specifiers_or_shell_variables
test_legacy_simple_lines_remain_byte_identical
test_invalid_values_and_names_fail_without_value_disclosure
test_byte_and_entry_limits_are_enforced
test_settings_survive_port_allocation_update_and_rollback
test_substituted_installed_settings_cannot_activate
test_consumption_independently_rechecks_installed_settings
test_altered_request_cannot_clean_up_prepared_settings
