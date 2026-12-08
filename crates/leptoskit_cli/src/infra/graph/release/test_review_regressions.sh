#!/usr/bin/env bash
# Benign deterministic review regressions; no real services are launched.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

PORT_COUNTER=49000

setup_regression_fixture() {
	test_setup_root
	use_mock_runtime
	use_mock_processes
	PORT_COUNTER=49000
	inst_allocate() {
		INST_ALLOCATED_ADDR="127.0.0.1:${PORT_COUNTER}"
		PORT_COUNTER=$((PORT_COUNTER + 1))
		return 0
	}
}

test_rollback_preserves_unselected_effective_route() {
	setup_regression_fixture
	local template='{"routes":[{"handler":"reverse_proxy","upstreams":[{"dial":"127.0.0.1:9001"}]},{"handler":"reverse_proxy","upstreams":[{"dial":"127.0.0.1:9002"}]}]}'

	make_two_svc_req() {
		local version="$1"
		local unit="$2"
		local req host op
		req="$(make_exec_request "$TEST_ROOT" "$version" "$version" "$unit")"
		req="$(jq -c --argjson tmpl "$template" '.host.edge = $tmpl' <<<"$req")"
		if [[ "$unit" == "services.accounts" ]]; then
			req="$(jq -c --arg u "$unit" '.host.executables[$u].address = "127.0.0.1:9002" | .host.executables[$u].environment.PLAY_BIND = "127.0.0.1:9002"' <<<"$req")"
		fi
		host="$(jq -cS '.host' <<<"$req")"
		op="$(lk_sha256_str "$(jq -ncS --arg v "$version" --argjson h "$host" '[$v, $h]')")"
		jq -c --arg op "$op" '.operation = $op' <<<"$req"
	}

	deploy_request "$(make_two_svc_req "b1" "services.accounts")"
	local a1 first_tx orig_edge orig_routes orig_hist
	a1="$(make_two_svc_req "a1" "services.compiler")"
	deploy_request "$a1"
	first_tx="$(jq -r '.transaction' <<<"$HOST_RESULT_JSON")"
	orig_edge="${TEST_ROOT}/edge/releases/${first_tx}/config.json"
	orig_routes="$(cat "$orig_edge")"
	orig_hist="$(cat "${TEST_ROOT}/transactions/${first_tx}.json")"

	deploy_request "$(make_two_svc_req "b2" "services.accounts")"
	deploy_request "$(make_two_svc_req "a2" "services.compiler")"

	local expected actual res_tx
	expected="$(jq -r --arg r "${TEST_ROOT}/units/services.accounts/releases/b2" '.[$r].address' "${TEST_RT_DIR}/running.json")"
	deploy_request "$(jq -c '.rollback = true' <<<"$a1")"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "rollback complete"
	res_tx="$(jq -r '.transaction' <<<"$HOST_RESULT_JSON")"
	assert_ne "$first_tx" "$res_tx" "rollback created fresh transaction"
	assert_eq "$(cat "$orig_edge")" "$orig_routes" "original edge untouched"
	assert_eq "$(cat "${TEST_ROOT}/transactions/${first_tx}.json")" "$orig_hist" "original history untouched"
	actual="$(jq -r '.routes[1].upstreams[0].dial' "${TEST_ROOT}/edge/current/config.json")"
	assert_eq "$actual" "$expected" "completed rollback preserved unselected live instance route"
	echo "PASS test_rollback_preserves_unselected_effective_route"
}

test_version_mismatch_does_not_cancel_prepared_candidate() {
	setup_regression_fixture
	local req before_j before_ev
	req="$(make_exec_request "$TEST_ROOT")"
	machine_run "$req"
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"

	if machine_run "$(jq -c '.version = "different"' <<<"$req")"; then
		fail "version mismatch unexpectedly succeeded"
	fi
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "prepared" "phase remained prepared"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	[[ ! -e "${TEST_ROOT}/units/services.compiler/releases/different" ]] || fail "different release created"
	jq -e --arg r "${TEST_ROOT}/units/services.compiler/releases/v1" 'has($r)' "${TEST_RT_DIR}/running.json" >/dev/null || fail "v1 stopped"
	echo "PASS test_version_mismatch_does_not_cancel_prepared_candidate"
}

test_rejected_host_intent_and_action_preserve_prepared_context() {
	setup_regression_fixture
	local req before_j before_ev changed_host cand
	req="$(make_exec_request "$TEST_ROOT")"
	machine_run "$req"
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"

	changed_host="$(jq -c '.host.executables["services.compiler"].environment.FEATURE = "changed"' <<<"$req")"
	for cand in \
		"$changed_host" \
		"$(jq -c '.rollback = true' <<<"$req")" \
		"$(jq -c '.rollback = "true"' <<<"$req")" \
		"$(jq -c '.action = "unknown"' <<<"$req")" \
		"$(jq -c '.action = "activate" | .version = "different"' <<<"$req")"; do
		if machine_run "$cand"; then
			fail "rejected request unexpectedly succeeded"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
		assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	done

	machine_run "$(jq -c '.action = "activate"' <<<"$req")"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "original activation succeeded"
	echo "PASS test_rejected_host_intent_and_action_preserve_prepared_context"
}

test_prior_edge_change_after_preparation_prevents_promotion() {
	setup_regression_fixture
	local first first_tx second cur_edge
	first="$(make_exec_request "$TEST_ROOT")"
	deploy_request "$first"
	first_tx="$(jq -r '.transaction' <<<"$HOST_RESULT_JSON")"

	second="$(make_exec_request "$TEST_ROOT" "v2" "second")"
	machine_run "$second"

	cur_edge="${TEST_ROOT}/edge/releases/${first_tx}/config.json"
	jq -cS '.routes[0].upstreams[0].dial = "127.0.0.1:49199"' "$cur_edge" >"${cur_edge}.new"
	mv -f -- "${cur_edge}.new" "$cur_edge"
	chmod 644 "$cur_edge"

	if machine_run "$(jq -c '.action = "activate"' <<<"$second")"; then
		fail "promotion succeeded despite changed prior edge"
	fi
	assert_contains "$LK_ERR" "previous edge changed" "previous edge error"
	assert_ne "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "complete" "not complete"
	jq -e --arg r "${TEST_ROOT}/units/services.compiler/releases/v1" 'has($r)' "${TEST_RT_DIR}/running.json" >/dev/null || fail "v1 not running"
	jq -e --arg r "${TEST_ROOT}/units/services.compiler/releases/v2" 'has($r) | not' "${TEST_RT_DIR}/running.json" >/dev/null || fail "v2 still running"
	echo "PASS test_prior_edge_change_after_preparation_prevents_promotion"
}

test_rollback_preserves_unselected_effective_route
test_version_mismatch_does_not_cancel_prepared_candidate
test_rejected_host_intent_and_action_preserve_prepared_context
test_prior_edge_change_after_preparation_prevents_promotion
