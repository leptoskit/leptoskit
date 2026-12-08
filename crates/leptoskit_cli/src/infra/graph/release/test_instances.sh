#!/usr/bin/env bash
# Production release state machine with deterministic application processes.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

rel_path() {
	local ver="$1"
	local unit="${2:-services.compiler}"
	printf '%s/units/%s/releases/%s' "$TEST_ROOT" "$unit" "$ver"
}

running_keys() {
	jq -c 'keys | sort' "${TEST_RT_DIR}/running.json"
}

enabled_keys() {
	jq -c 'sort' "${TEST_RT_DIR}/enabled.json"
}

test_candidate_coexists_until_fresh_activation_then_old_instance_retires() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first second r1 r2 a1 a2
	first="$(make_exec_request "$TEST_ROOT")"
	second="$(make_exec_request "$TEST_ROOT" "v2" "binary two")"
	r1="$(rel_path v1)"
	r2="$(rel_path v2)"

	deploy_request "$first"
	machine_run "$second"
	assert_eq "$(running_keys)" "$(jq -nc --arg a "$r1" --arg b "$r2" '[$a, $b] | sort')" "both running during prepare"
	assert_eq "$(enabled_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "only v1 enabled during prepare"
	a1="$(jq -r --arg r "$r1" '.[$r].address' "${TEST_RT_DIR}/running.json")"
	a2="$(jq -r --arg r "$r2" '.[$r].address' "${TEST_RT_DIR}/running.json")"
	assert_ne "$a1" "$a2" "distinct ports"
	host_pointer "${TEST_ROOT}/units/services.compiler/current"
	assert_eq "$HOST_POINTER_VAL" "releases/v1" "current still v1"

	machine_run "$(jq -c '.action = "activate"' <<<"$second")"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "v2 complete"
	assert_eq "$(running_keys)" "$(jq -nc --arg b "$r2" '[$b]')" "only v2 running"
	assert_eq "$(enabled_keys)" "$(jq -nc --arg b "$r2" '[$b]')" "only v2 enabled"
	assert_eq "$(jq -r '.routes[0].upstreams[0].dial' "${TEST_ROOT}/edge/current/config.json")" "$a2" "edge routes to v2"
	assert_eq "$(jq -r '.observations["services.compiler"].attestation' <<<"$HOST_RESULT_JSON")" "absent" "attestation absent"
	echo "PASS test_candidate_coexists_until_fresh_activation_then_old_instance_retires"
}

test_stopped_old_instance_is_restarted_for_checked_rollback() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first r1 rb
	first="$(make_exec_request "$TEST_ROOT")"
	r1="$(rel_path v1)"
	deploy_request "$first"
	deploy_request "$(make_exec_request "$TEST_ROOT" "v2" "binary two")"
	rb="$(jq -c '.rollback = true' <<<"$first")"
	deploy_request "$rb"
	assert_eq "$(running_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 restarted"
	assert_eq "$(enabled_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 enabled"
	deploy_request "$rb"
	assert_eq "$(running_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "retry rollback keeps v1"
	echo "PASS test_stopped_old_instance_is_restarted_for_checked_rollback"
}

test_bad_payload_has_no_started_process_or_success_record() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req bad_b64
	req="$(make_exec_request "$TEST_ROOT")"
	bad_b64="$(printf '%s' "different" | base64 | tr -d '\r\n')"
	req="$(jq -c --arg b "$bad_b64" '.backends["services.compiler"] = $b' <<<"$req")"
	if deploy_request "$req"; then
		fail "bad payload succeeded"
	fi
	assert_contains "$LK_ERR" "copied executable differs" "bad payload error"
	assert_eq "$(running_keys)" "[]" "no running process"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "journal reverted"
	echo "PASS test_bad_payload_has_no_started_process_or_success_record"
}

test_partial_candidate_start_is_cleaned_without_stopping_previous() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local r1
	r1="$(rel_path v1)"
	deploy_request "$(make_exec_request "$TEST_ROOT")"
	RT_PROC_REJECTED="v2"
	if deploy_request "$(make_exec_request "$TEST_ROOT" "v2" "bad runtime")"; then
		fail "rejected candidate succeeded"
	fi
	assert_eq "$(running_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 stayed running"
	assert_eq "$(enabled_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 stayed enabled"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "reverted"
	echo "PASS test_partial_candidate_start_is_cleaned_without_stopping_previous"
}

test_route_failure_restores_old_process_and_stops_candidate() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local r1
	r1="$(rel_path v1)"
	deploy_request "$(make_exec_request "$TEST_ROOT")"
	RT_REJECTED_VERSIONS="v2"
	if deploy_request "$(make_exec_request "$TEST_ROOT" "v2" "binary two")"; then
		fail "rejected active route succeeded"
	fi
	assert_eq "$(running_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 restored"
	assert_eq "$(enabled_keys)" "$(jq -nc --arg a "$r1" '[$a]')" "v1 enabled"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "reverted"
	echo "PASS test_route_failure_restores_old_process_and_stops_candidate"
}

test_failed_cleanup_retains_operation_ownership() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	RT_PROC_REJECTED="v1"
	RT_PROC_REJECT_STOP="v1"
	local first
	first="$(make_exec_request "$TEST_ROOT")"
	if deploy_request "$first"; then
		fail "rejected v1 succeeded"
	fi
	local ph
	ph="$(jq -r '.phase' "${TEST_ROOT}/journal.json")"
	assert_ne "$ph" "complete" "not complete"
	assert_ne "$ph" "reverted" "not reverted"
	if deploy_request "$(make_exec_request "$TEST_ROOT" "v2")"; then
		fail "v2 stole failed cleanup journal"
	fi
	assert_contains "$LK_ERR" "another operation owns" "ownership error"

	RT_PROC_REJECTED=""
	RT_PROC_REJECT_STOP=""
	deploy_request "$first"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "complete" "retry completed"
	echo "PASS test_failed_cleanup_retains_operation_ownership"
}

test_same_version_different_contract_never_starts() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	deploy_request "$(make_exec_request "$TEST_ROOT")"
	local req host op before_ev
	req="$(make_exec_request "$TEST_ROOT")"
	req="$(jq -c '.host.executables["services.compiler"].environment.FEATURE = "changed"' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$host")"
	req="$(jq -c --arg op "$op" '.operation = $op' <<<"$req")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
	if deploy_request "$req"; then
		fail "different contract same version succeeded"
	fi
	assert_contains "$LK_ERR" "process request differs" "process request error"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "no events"
	echo "PASS test_same_version_different_contract_never_starts"
}

test_changed_process_and_edge_after_prepare_are_not_reauthorized() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req path tx edge
	req="$(make_exec_request "$TEST_ROOT")"
	machine_run "$req"
	path="$(rel_path v1)/process.json"
	jq -cS '.address = "127.0.0.1:9999" | .environment.PLAY_BIND = "127.0.0.1:9999"' "$path" >"${path}.new"
	host_atomic_file "$path" "${path}.new" 600
	rm -f -- "${path}.new"

	tx="$(jq -r '.transaction' "${TEST_ROOT}/journal.json")"
	edge="${TEST_ROOT}/edge/releases/${tx}/config.json"
	jq -cS '.routes[0].upstreams[0].dial = "127.0.0.1:9999"' "$edge" >"${edge}.new"
	host_atomic_file "$edge" "${edge}.new" 644
	rm -f -- "${edge}.new"

	if machine_run "$(jq -c '.action = "activate"' <<<"$req")"; then
		fail "mutated process+edge activated"
	fi
	assert_contains "$LK_ERR" "changed after preparation" "mutated prepare error"
	host_pointer "${TEST_ROOT}/units/services.compiler/current"
	assert_eq "$HOST_POINTER_VAL" "" "no current pointer"
	echo "PASS test_changed_process_and_edge_after_prepare_are_not_reauthorized"
}

test_process_receipt_and_executable_modes_are_checked() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req name p orig_mode
	req="$(make_exec_request "$TEST_ROOT")"
	machine_run "$req"
	for name in backend process.json process-request.json; do
		p="$(rel_path v1)/${name}"
		lk_lstat_fields "$p"
		orig_mode="$ST_MODE_OCT"
		chmod 644 "$p"
		if machine_run "$(jq -c '.action = "activate"' <<<"$req")"; then
			fail "bad mode on ${name} activated"
		fi
		chmod "$orig_mode" "$p"
	done
	echo "PASS test_process_receipt_and_executable_modes_are_checked"
}

test_docs_only_update_preserves_application_pid_contract_and_binding() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first before_run before_ev before_hist docs host op r1 expected_addr
	first="$(make_exec_request "$TEST_ROOT")"
	deploy_request "$first"
	r1="$(rel_path v1)"
	before_run="$(cat "${TEST_RT_DIR}/running.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
	before_hist="$(cat "${TEST_ROOT}/units/services.compiler/journal.json")"
	expected_addr="$(jq -r --arg r "$r1" '.[$r].address' "${TEST_RT_DIR}/running.json")"

	docs="$(jq -c '.host.units = {"frontends.docs": {}} | .host.executables = {} | .host.routes = {} | .version = "docs2"' <<<"$first")"
	host="$(jq -cS '.host' <<<"$docs")"
	op="$(lk_sha256_str "$host")"
	docs="$(jq -c --arg op "$op" '.operation = $op' <<<"$docs")"
	deploy_request "$docs"

	assert_eq "$(cat "${TEST_RT_DIR}/running.json")" "$before_run" "running unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	assert_eq "$(cat "${TEST_ROOT}/units/services.compiler/journal.json")" "$before_hist" "compiler journal unchanged"
	assert_eq "$(jq -r '.routes[0].upstreams[0].dial' "${TEST_ROOT}/edge/current/config.json")" "$expected_addr" "edge kept live compiler port"
	echo "PASS test_docs_only_update_preserves_application_pid_contract_and_binding"
}

test_interrupted_promotion_or_retirement_restores_before_retry() {
	local point
	for point in installing installed:services.compiler candidates_started prepared before_units switched:services.compiler before_edge after_edge after_restart before_retirement after_retirement complete; do
		test_setup_root
		use_mock_runtime
		use_mock_processes
		local first second r1 r2 rc=0
		first="$(make_exec_request "$TEST_ROOT")"
		second="$(make_exec_request "$TEST_ROOT" "v2" "second")"
		deploy_request "$first"

		FAULT_POINT="$point"
		deploy_request "$second" || rc=$?
		FAULT_POINT=""
		assert_eq "$rc" "99" "faulted at ${point}"

		if [[ "$point" != "complete" ]]; then
			assert_ne "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "complete" "not complete at ${point}"
		fi
		deploy_request "$second"
		r1="$(rel_path v1)"
		r2="$(rel_path v2)"
		assert_eq "$(running_keys)" "$(jq -nc --arg b "$r2" '[$b]')" "v2 running after ${point}"
		assert_eq "$(enabled_keys)" "$(jq -nc --arg b "$r2" '[$b]')" "v2 enabled after ${point}"
		jq -e --arg a "$r1" 'has($a) | not' "${TEST_RT_DIR}/running.json" >/dev/null || fail "v1 still running after ${point}"
	done
	echo "PASS test_interrupted_promotion_or_retirement_restores_before_retry"
}

test_one_service_update_and_rollback_preserve_other_instance_and_history() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local first host op
	first="$(make_exec_request "$TEST_ROOT")"
	first="$(jq -c '
		.host.executables["services.accounts"] = (.host.executables["services.compiler"] | .address = "127.0.0.1:9002" | .environment.PLAY_BIND = "127.0.0.1:9002")
		| .host.units["services.accounts"] = {}
		| .host.routes["services.accounts"] = {domain: "accounts.example", mount: "/"}
		| .host.edge.routes += [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:9002"}]}]
		| .backends["services.accounts"] = .backends["services.compiler"]
	' <<<"$first")"
	host="$(jq -cS '.host' <<<"$first")"
	op="$(lk_sha256_str "$host")"
	first="$(jq -c --arg op "$op" '.operation = $op' <<<"$first")"
	deploy_request "$first"

	local acct_rel acct_contract acct_hist before_ev_count
	acct_rel="$(rel_path v1 services.accounts)"
	acct_contract="$(jq -cS --arg r "$acct_rel" '.[$r]' "${TEST_RT_DIR}/running.json")"
	acct_hist="$(cat "${TEST_ROOT}/units/services.accounts/journal.json")"
	before_ev_count="$(wc -l <"${TEST_RT_DIR}/events.tsv" | tr -d '[:space:]')"

	local second rb
	second="$(make_exec_request "$TEST_ROOT" "v2" "second compiler")"
	second="$(jq -c --argjson edge "$(jq -c '.host.edge' <<<"$first")" '.host.edge = $edge' <<<"$second")"
	host="$(jq -cS '.host' <<<"$second")"
	op="$(lk_sha256_str "$host")"
	second="$(jq -c --arg op "$op" '.operation = $op' <<<"$second")"
	deploy_request "$second"

	rb="$(jq -c 'del(.host.executables["services.accounts"], .host.units["services.accounts"], .host.routes["services.accounts"]) | .rollback = true' <<<"$first")"
	host="$(jq -cS '.host' <<<"$rb")"
	op="$(lk_sha256_str "$host")"
	rb="$(jq -c --arg op "$op" '.operation = $op' <<<"$rb")"
	deploy_request "$rb"

	assert_eq "$(jq -cS --arg r "$acct_rel" '.[$r]' "${TEST_RT_DIR}/running.json")" "$acct_contract" "accounts contract untouched"
	assert_eq "$(cat "${TEST_ROOT}/units/services.accounts/journal.json")" "$acct_hist" "accounts journal untouched"
	if tail -n +"$((before_ev_count + 1))" "${TEST_RT_DIR}/events.tsv" | grep -Fq "$acct_rel"; then
		fail "accounts process had events during compiler update/rollback"
	fi
	assert_eq "$(jq -r '.routes[1].upstreams[0].dial' "${TEST_ROOT}/edge/current/config.json")" "$(jq -r '.address' <<<"$acct_contract")" "edge kept accounts route"
	echo "PASS test_one_service_update_and_rollback_preserve_other_instance_and_history"
}

test_old_contract_substitution_blocks_recovery_without_success() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	deploy_request "$(make_exec_request "$TEST_ROOT")"
	local second rc=0
	second="$(make_exec_request "$TEST_ROOT" "v2" "new")"
	FAULT_POINT="after_retirement"
	deploy_request "$second" || rc=$?
	FAULT_POINT=""
	assert_eq "$rc" "99" "interrupted after_retirement"

	local path orig
	path="$(rel_path v1)/process.json"
	orig="$(cat "$path")"
	jq -cS '.address = "127.0.0.1:9999" | .environment.PLAY_BIND = "127.0.0.1:9999"' "$path" >"${path}.new"
	host_atomic_file "$path" "${path}.new" 600
	rm -f -- "${path}.new"

	if machine_run "$second"; then
		fail "mutated prior contract allowed recovery"
	fi
	assert_contains "$LK_ERR" "previous process contract changed" "prior contract error"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "retiring" "stayed in retiring"

	host_atomic_str "$path" "$orig" 600
	deploy_request "$second"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "complete" "recovery completed after restore"
	echo "PASS test_old_contract_substitution_blocks_recovery_without_success"
}

test_static_ssr_assets_and_backend_share_a_release() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req data sha b64 host op
	data="asset"
	sha="$(lk_sha256_str "$data")"
	b64="$(printf '%s' "$data" | base64 | tr -d '\r\n')"
	req="$(make_exec_request "$TEST_ROOT" "v1" "binary one" "frontends.site")"
	req="$(jq -c --arg sha "$sha" --argjson sz "${#data}" --arg b64 "$b64" '
		.host.units["frontends.site"] = {"index.html": {kind: "file", mode: 420, size: $sz, sha256: $sha}}
		| .files["frontends.site/index.html"] = $b64
	' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$(jq -ncS --argjson h "$host" '["v1", $h]')")"
	req="$(jq -c --arg op "$op" '.operation = $op' <<<"$req")"

	deploy_request "$req"
	assert_eq "$(cat "$(rel_path v1 frontends.site)/assets/index.html")" "$data" "SSR assets written"
	jq -e --arg r "$(rel_path v1 frontends.site)" 'has($r)' "${TEST_RT_DIR}/running.json" >/dev/null || fail "SSR backend not running"
	echo "PASS test_static_ssr_assets_and_backend_share_a_release"
}

test_edge_materialization_cannot_change_routes_or_tls_policy() {
	test_setup_root
	local tmpl prev
	tmpl='{"routes":[{"handler":"reverse_proxy","upstreams":[{"dial":"127.0.0.1:9001"}]}]}'
	prev='{"routes":[{"handler":"reverse_proxy","upstreams":[{"dial":"127.0.0.1:49123"}]}]}'
	inst_render_edge "$tmpl" "$prev" "{}" || fail "render_edge failed: ${LK_ERR}"
	assert_eq "$(jq -cS '.' <<<"$INST_RENDERED_EDGE_JSON")" "$(jq -cS '.' <<<"$prev")" "previous preserved"

	prev="$(jq -c '.routes[0].new_policy = true' <<<"$prev")"
	if inst_render_edge "$tmpl" "$prev" "{}"; then
		fail "mutated route policy accepted"
	fi
	assert_contains "$LK_ERR" "changed beyond" "policy error"
	echo "PASS test_edge_materialization_cannot_change_routes_or_tls_policy"
}

test_unit_order_starts_dependencies_before_dependents_and_rejects_invalid_lists() {
	test_setup_root
	use_mock_runtime
	use_mock_processes

	local req db_bin db_sha db_b64 host op
	db_bin="db-binary"
	db_sha="$(lk_sha256_str "$db_bin")"
	db_b64="$(printf '%s' "$db_bin" | base64 | tr -d '\r\n')"
	req="$(make_exec_request "$TEST_ROOT" "v1" "binary one" "services.api")"
	req="$(jq -c --arg sha "$db_sha" --argjson sz "${#db_bin}" --arg b64 "$db_b64" '
		.host.units["services.zdb"] = {}
		| .host.executables["services.zdb"] = (
			.host.executables["services.api"]
			| .account = "lk-db"
			| .address = "127.0.0.1:9002"
			| .environment.PLAY_BIND = "127.0.0.1:9002"
			| .backend = {mode: 493, size: $sz, sha256: $sha}
		)
		| .backends["services.zdb"] = $b64
		| .host.unit_order = ["services.zdb", "services.api"]
	' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$host")"
	req="$(jq -c --arg op "$op" '.operation = $op' <<<"$req")"
	deploy_request "$req"

	local first_two expected_two
	first_two="$(awk -F'\t' '$1 == "start" {print $2}' "${TEST_RT_DIR}/events.tsv" | head -n 2)"
	expected_two="$(printf '%s\n%s' "$(rel_path v1 services.zdb)" "$(rel_path v1 services.api)")"
	assert_eq "$first_two" "$expected_two" "zdb started before api"

	local invalid
	invalid="$(jq -c '.host.unit_order = ["services.zdb"]' <<<"$req")"
	if machine_run "$invalid"; then
		fail "incomplete unit_order accepted"
	fi
	assert_contains "$LK_ERR" "unit_order must name every selected unit" "unit_order error"
	echo "PASS test_unit_order_starts_dependencies_before_dependents_and_rejects_invalid_lists"
}

test_candidate_coexists_until_fresh_activation_then_old_instance_retires
test_stopped_old_instance_is_restarted_for_checked_rollback
test_bad_payload_has_no_started_process_or_success_record
test_partial_candidate_start_is_cleaned_without_stopping_previous
test_route_failure_restores_old_process_and_stops_candidate
test_failed_cleanup_retains_operation_ownership
test_same_version_different_contract_never_starts
test_changed_process_and_edge_after_prepare_are_not_reauthorized
test_process_receipt_and_executable_modes_are_checked
test_docs_only_update_preserves_application_pid_contract_and_binding
test_interrupted_promotion_or_retirement_restores_before_retry
test_one_service_update_and_rollback_preserve_other_instance_and_history
test_old_contract_substitution_blocks_recovery_without_success
test_static_ssr_assets_and_backend_share_a_release
test_edge_materialization_cannot_change_routes_or_tls_policy
test_unit_order_starts_dependencies_before_dependents_and_rejects_invalid_lists
