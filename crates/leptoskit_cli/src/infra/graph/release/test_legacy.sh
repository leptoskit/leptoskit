#!/usr/bin/env bash
# Old-worker journal recovery, using real files and deterministic processes.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

LEGACY_REQ=""
LEGACY_EDGE=""

setup_legacy_exec_fixture() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first req tx op
	first="$(make_exec_request "$TEST_ROOT")"
	deploy_request "$first"
	deploy_request "$(make_exec_request "$TEST_ROOT" "v2" "two")"
	req="$(jq -c '.rollback = true' <<<"$first")"
	machine_run "$req"

	tx="$(jq -r '.transaction' "${TEST_ROOT}/journal.json")"
	op="$(jq -r '.operation' "${TEST_ROOT}/journal.json")"
	LEGACY_EDGE="${TEST_ROOT}/edge/releases/${op}"
	mv -- "${TEST_ROOT}/edge/releases/${tx}" "$LEGACY_EDGE"

	local tmp_j="${TEST_SCRATCH}/legacy-j.json"
	jq -cS 'del(.transaction, .rollback)' "${TEST_ROOT}/journal.json" >"$tmp_j"
	machine_record "$TEST_ROOT" "${TEST_ROOT}/journal.json" "$tmp_j"
	LEGACY_REQ="$req"
}

test_prepare_and_direct_activate_recreate_transaction() {
	local action
	for action in prepare activate; do
		setup_legacy_exec_fixture
		local old_cfg retry op r1
		old_cfg="$(cat "${LEGACY_EDGE}/config.json")"
		op="$(jq -r '.operation' <<<"$LEGACY_REQ")"
		retry="$(jq -c --arg a "$action" '.action = $a' <<<"$LEGACY_REQ")"
		if [[ "$action" == "activate" ]]; then
			retry="$(jq -c 'del(.files, .backends, .caddy)' <<<"$retry")"
		fi
		machine_run "$retry" || fail "legacy ${action} failed: ${LK_ERR}"
		assert_eq "$(jq -r '.rollback' <<<"$HOST_RESULT_JSON")" "true" "rollback true"
		assert_ne "$(jq -r '.transaction' <<<"$HOST_RESULT_JSON")" "$op" "fresh transaction"
		assert_eq "$(cat "${LEGACY_EDGE}/config.json")" "$old_cfg" "legacy edge untouched"
		if [[ "$action" == "prepare" ]]; then
			machine_run "$(jq -c '.action = "activate"' <<<"$LEGACY_REQ")" || fail "post-prepare activate failed: ${LK_ERR}"
		fi
		assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "complete"
		r1="${TEST_ROOT}/units/services.compiler/releases/v1"
		assert_eq "$(jq -c 'keys | sort' "${TEST_RT_DIR}/running.json")" "$(jq -nc --arg a "$r1" '[$a]')" "v1 running"
	done
	echo "PASS test_prepare_and_direct_activate_recreate_transaction"
}

test_request_mismatch_leaves_legacy_candidate_untouched() {
	setup_legacy_exec_fixture
	local before_j before_ev c
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"

	for c in \
		"$(jq -c '.host.executables["services.compiler"].account = "other"' <<<"$LEGACY_REQ")" \
		"$(jq -c '.version = "other"' <<<"$LEGACY_REQ")" \
		"$(jq -c '.operation = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"' <<<"$LEGACY_REQ")"; do
		if machine_run "$c"; then
			fail "mismatched legacy request succeeded"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
		assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	done
	echo "PASS test_request_mismatch_leaves_legacy_candidate_untouched"
}

test_prior_and_candidate_substitution_cannot_enter_cleanup() {
	local target
	for target in prior_edge prior_backend candidate; do
		setup_legacy_exec_fixture
		local prev_edge p before_j before_ev
		prev_edge="$(jq -r '.previous_edge' "${TEST_ROOT}/journal.json")"
		case "$target" in
		prior_edge) p="${TEST_ROOT}/edge/${prev_edge}/config.json" ;;
		prior_backend) p="${TEST_ROOT}/units/services.compiler/releases/v2/backend" ;;
		candidate) p="${TEST_ROOT}/units/services.compiler/releases/v1/backend" ;;
		esac
		printf 'changed' >"$p"
		before_j="$(cat "${TEST_ROOT}/journal.json")"
		before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
		if machine_run "$LEGACY_REQ"; then
			fail "substituted ${target} succeeded"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
		assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	done
	echo "PASS test_prior_and_candidate_substitution_cannot_enter_cleanup"
}

test_interrupted_legacy_recovery_retains_new_intent() {
	local point action
	for point in legacy_recovery legacy_restored; do
		for action in prepare activate; do
			setup_legacy_exec_fixture
			FAULT_POINT="$point"
			local rc=0
			machine_run "$(jq -c --arg a "$action" '.action = $a' <<<"$LEGACY_REQ")" || rc=$?
			FAULT_POINT=""
			assert_eq "$rc" "99" "interrupted at ${point}/${action}"

			local before_j before_ev
			before_j="$(cat "${TEST_ROOT}/journal.json")"
			before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
			if machine_run "$(jq -c '.rollback = false' <<<"$LEGACY_REQ")"; then
				fail "flipped rollback intent succeeded"
			fi
			assert_contains "$LK_ERR" "rollback intent differs" "rollback intent error"
			assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
			assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
			deploy_request "$LEGACY_REQ"
			assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "retried legacy completed"
		done
	done
	echo "PASS test_interrupted_legacy_recovery_retains_new_intent"
}

test_recovery_rebuilds_stale_unselected_route() {
	setup_legacy_exec_fixture
	local prev_edge prev_cfg tmpl host_bind rend_sha fn sha tmp_j
	prev_edge="$(jq -r '.previous_edge' "${TEST_ROOT}/journal.json")"
	prev_cfg="${TEST_ROOT}/edge/${prev_edge}/config.json"

	LEGACY_REQ="$(jq -c '.host.edge.routes += [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:9002"}]}]' <<<"$LEGACY_REQ")"
	tmpl="$(jq -cS '.host.edge' <<<"$LEGACY_REQ")"

	jq -cS '.routes += [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:49002"}]}]' "$prev_cfg" >"${prev_cfg}.new"
	mv -f -- "${prev_cfg}.new" "$prev_cfg"
	chmod 644 "$prev_cfg"
	printf '%s' "$tmpl" >"${prev_cfg%/*}/template.json"
	chmod 644 "${prev_cfg%/*}/template.json"

	jq -cS '.routes += [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:49000"}]}]' "${LEGACY_EDGE}/config.json" >"${LEGACY_EDGE}/config.json.new"
	mv -f -- "${LEGACY_EDGE}/config.json.new" "${LEGACY_EDGE}/config.json"
	chmod 644 "${LEGACY_EDGE}/config.json"
	printf '%s' "$tmpl" >"${LEGACY_EDGE}/template.json"
	chmod 644 "${LEGACY_EDGE}/template.json"

	host_bind="$(lk_sha256_str "$(jq -cS '.host' <<<"$LEGACY_REQ")")"
	rend_sha="$(lk_sha256_file "${LEGACY_EDGE}/config.json")"
	tmp_j="${TEST_SCRATCH}/rebuilt-j.json"
	jq -cS --arg b "$host_bind" --arg r "$rend_sha" '.binding = $b | .rendered_edge_sha256 = $r' "${TEST_ROOT}/journal.json" >"$tmp_j"
	while IFS= read -r fn; do
		[[ -n "$fn" ]] || continue
		sha="$(lk_sha256_file "${prev_cfg%/*}/${fn}")"
		jq -cS --arg k "$fn" --arg s "$sha" '.previous_edge_pins[$k] = $s' "$tmp_j" >"${tmp_j}.n"
		mv -f -- "${tmp_j}.n" "$tmp_j"
	done < <(jq -r '.previous_edge_pins | keys[]' "$tmp_j")
	machine_record "$TEST_ROOT" "${TEST_ROOT}/journal.json" "$tmp_j"

	deploy_request "$LEGACY_REQ"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "complete"
	assert_eq "$(jq -r '.routes[1].upstreams[0].dial' "${TEST_ROOT}/edge/current/config.json")" "127.0.0.1:49002" "preserved newer unselected route"
	host_pointer "${TEST_ROOT}/edge/current"
	assert_ne "$HOST_POINTER_VAL" "releases/$(jq -r '.operation' <<<"$LEGACY_REQ")" "did not promote stale edge"
	echo "PASS test_recovery_rebuilds_stale_unselected_route"
}

make_original_static_journal() {
	local req="$1"
	local tx op edge tmp_j
	tx="$(jq -r '.transaction' "${TEST_ROOT}/journal.json")"
	op="$(jq -r '.operation' <<<"$req")"
	edge="${TEST_ROOT}/edge/releases/${op}"
	mv -- "${TEST_ROOT}/edge/releases/${tx}" "$edge"
	rm -f -- "${edge}/template.json"
	tmp_j="${TEST_SCRATCH}/orig-j.json"
	jq -cS 'del(.transaction, .rollback, .rendered_edge_sha256, .installed_processes, .previous_processes, .observations)' "${TEST_ROOT}/journal.json" >"$tmp_j"
	machine_record "$TEST_ROOT" "${TEST_ROOT}/journal.json" "$tmp_j"
	LEGACY_EDGE="$edge"
}

setup_original_static_fixture() {
	local proxy="${1:-0}"
	test_setup_root
	use_mock_runtime
	local req
	req="$(make_static_request "$TEST_ROOT")"
	if [[ "$proxy" == "1" ]]; then
		req="$(jq -c '.host.edge = {routes: [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:9001"}]}]}' <<<"$req")"
	fi
	machine_run "$req"
	make_original_static_journal "$req"
	LEGACY_REQ="$req"
}

test_original_static_prepare_and_payload_free_activation() {
	local action
	for action in prepare activate; do
		setup_original_static_fixture 0
		local retry op
		op="$(jq -r '.operation' <<<"$LEGACY_REQ")"
		retry="$(jq -c --arg a "$action" '.action = $a | .recovery = true' <<<"$LEGACY_REQ")"
		if [[ "$action" == "activate" ]]; then
			retry="$(jq -c 'del(.files, .caddy)' <<<"$retry")"
		fi
		machine_run "$retry" || fail "static legacy ${action} failed: ${LK_ERR}"
		if [[ "$action" == "prepare" ]]; then
			machine_run "$(jq -c '.action = "activate"' <<<"$retry")" || fail "static legacy activate failed: ${LK_ERR}"
		fi
		assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "complete"
		assert_ne "$(jq -r '.transaction' <<<"$HOST_RESULT_JSON")" "$op" "new tx"
		host_pointer "${TEST_ROOT}/units/frontends.docs/current"
		assert_eq "$HOST_POINTER_VAL" "releases/v1" "current v1"
	done
	echo "PASS test_original_static_prepare_and_payload_free_activation"
}

test_static_inputs_are_checked_before_recovery_mutation() {
	local target
	for target in assets caddy config mode; do
		setup_original_static_fixture 0
		case "$target" in
		assets) printf 'changed' >"${TEST_ROOT}/units/frontends.docs/releases/v1/assets/index.html" ;;
		caddy) printf 'changed' >"${LEGACY_EDGE}/caddy" ;;
		config) printf '{}' >"${LEGACY_EDGE}/config.json" ;;
		mode) chmod 600 "${LEGACY_EDGE}/config.json" ;;
		esac
		local before_j before_restarts
		before_j="$(cat "${TEST_ROOT}/journal.json")"
		before_restarts="$RT_RESTARTS"
		if machine_run "$(jq -c '.recovery = true' <<<"$LEGACY_REQ")"; then
			fail "tampered static ${target} recovered"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
		assert_eq "$RT_RESTARTS" "$before_restarts" "restarts unchanged"
		host_pointer "${TEST_ROOT}/units/frontends.docs/current"
		assert_eq "$HOST_POINTER_VAL" "" "no current pointer"
	done
	echo "PASS test_static_inputs_are_checked_before_recovery_mutation"
}

test_partial_derived_evidence_never_downgrades_to_static() {
	local field
	for field in installed_processes previous_processes; do
		setup_original_static_fixture 0
		local tmp_j="${TEST_SCRATCH}/part-j.json"
		jq -cS --arg f "$field" '.[$f] = {}' "${TEST_ROOT}/journal.json" >"$tmp_j"
		machine_record "$TEST_ROOT" "${TEST_ROOT}/journal.json" "$tmp_j"
		local before_j
		before_j="$(cat "${TEST_ROOT}/journal.json")"
		if machine_run "$(jq -c '.recovery = true' <<<"$LEGACY_REQ")"; then
			fail "partial derived ${field} downgraded to static"
		fi
		assert_contains "$LK_ERR" "rendered edge changed" "rendered edge error"
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	done
	echo "PASS test_partial_derived_evidence_never_downgrades_to_static"
}

test_executable_journal_cannot_drop_all_derived_checks() {
	test_setup_root
	use_mock_runtime
	use_mock_processes
	inst_allocate() {
		INST_ALLOCATED_ADDR="127.0.0.1:9001"
		return 0
	}
	local req before_j before_ev
	req="$(make_exec_request "$TEST_ROOT")"
	machine_run "$req"
	make_original_static_journal "$req"
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
	if machine_run "$(jq -c '.recovery = true' <<<"$req")"; then
		fail "executable journal dropped derived checks"
	fi
	assert_contains "$LK_ERR" "cannot authorize executable recovery" "exec recovery error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	echo "PASS test_executable_journal_cannot_drop_all_derived_checks"
}

test_static_configuration_cannot_acquire_derived_route_bindings() {
	setup_original_static_fixture 1
	jq -cS '.host.edge' <<<"$LEGACY_REQ" >"${LEGACY_EDGE}/template.json"
	chmod 644 "${LEGACY_EDGE}/template.json"
	jq -cS '.host.edge | .routes[0].upstreams[0].dial = "127.0.0.1:9002"' <<<"$LEGACY_REQ" >"${LEGACY_EDGE}/config.json"
	chmod 644 "${LEGACY_EDGE}/config.json"
	local before_j
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	if machine_run "$(jq -c '.recovery = true' <<<"$LEGACY_REQ")"; then
		fail "static config acquired derived route"
	fi
	assert_contains "$LK_ERR" "static configuration differs" "static config error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	host_pointer "${TEST_ROOT}/units/frontends.docs/current"
	assert_eq "$HOST_POINTER_VAL" "" "no current pointer"
	echo "PASS test_static_configuration_cannot_acquire_derived_route_bindings"
}

test_prepare_and_direct_activate_recreate_transaction
test_request_mismatch_leaves_legacy_candidate_untouched
test_prior_and_candidate_substitution_cannot_enter_cleanup
test_interrupted_legacy_recovery_retains_new_intent
test_recovery_rebuilds_stale_unselected_route
test_original_static_prepare_and_payload_free_activation
test_static_inputs_are_checked_before_recovery_mutation
test_partial_derived_evidence_never_downgrades_to_static
test_executable_journal_cannot_drop_all_derived_checks
test_static_configuration_cannot_acquire_derived_route_bindings
