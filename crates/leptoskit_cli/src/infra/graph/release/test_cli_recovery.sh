#!/usr/bin/env bash
# Historical CLI request identities at the real worker boundary.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

CTX_REQ=""
CTX_PLAN=""

make_context() {
	local req host plan op
	req="$(make_static_request "$TEST_ROOT")"
	host="$(jq -c '.host' <<<"$req")"
	plan="$(jq -ncS --argjson h "$host" '{
		format_version: 1,
		kind: "graph-static-release",
		version: "v1",
		installer_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
		transport_sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
		hosts: {web: $h}
	}')"
	op="$(lk_sha256_str "$plan")"
	CTX_REQ="$(jq -c --arg op "$op" '.operation = $op' <<<"$req")"
	CTX_PLAN="$plan"
}

test_replanned_context_cannot_claim_original_operation() {
	test_setup_root
	use_mock_runtime
	make_context
	machine_run "$CTX_REQ"
	local before current current_op host_changed op changed recovered
	before="$(cat "${TEST_ROOT}/journal.json")"
	current="$(jq -cS '.kind = "graph-release" | .installer_sha256 = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc" | .hosts.web += {executables: {}, linux_formats: {}}' <<<"$CTX_PLAN")"
	current_op="$(lk_sha256_str "$current")"
	host_changed="$(jq -c '.hosts.web' <<<"$current")"

	for op in "$current_op" "$(jq -r '.operation' <<<"$CTX_REQ")"; do
		changed="$(jq -c --argjson h "$host_changed" --arg op "$op" '.host = $h | .operation = $op | .recovery = true' <<<"$CTX_REQ")"
		if machine_run "$changed"; then
			fail "replanned context claimed original operation"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before" "journal unchanged"
	done

	recovered="$(jq -c '.recovery = true' <<<"$CTX_REQ")"
	machine_run "$recovered"
	machine_run "$(jq -c '.action = "activate"' <<<"$recovered")"
	assert_eq "$(jq -r '.operation' <<<"$HOST_RESULT_JSON")" "$(lk_sha256_str "$CTX_PLAN")" "recovered operation"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "recovered phase"
	echo "PASS test_replanned_context_cannot_claim_original_operation"
}

test_recovery_never_starts_an_absent_operation() {
	test_setup_root
	use_mock_runtime
	make_context
	if machine_run "$(jq -c '.recovery = true' <<<"$CTX_REQ")"; then
		fail "recovery started absent operation"
	fi
	assert_contains "$LK_ERR" "original journal operation" "absent recovery error"
	[[ ! -e "${TEST_ROOT}/journal.json" ]] || fail "journal created"
	[[ ! -e "${TEST_ROOT}/units" ]] || fail "units created"
	echo "PASS test_recovery_never_starts_an_absent_operation"
}

test_recovery_cannot_resurrect_an_older_completed_operation() {
	test_setup_root
	use_mock_runtime
	make_context
	deploy_request "$CTX_REQ"
	deploy_request "$(make_static_request "$TEST_ROOT" "v2" "next")"
	local before
	before="$(cat "${TEST_ROOT}/journal.json")"
	if machine_run "$(jq -c '.recovery = true' <<<"$CTX_REQ")"; then
		fail "recovery resurrected older operation"
	fi
	assert_contains "$LK_ERR" "original journal operation" "old recovery error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before" "journal unchanged"
	host_pointer "${TEST_ROOT}/units/frontends.docs/current"
	assert_eq "$HOST_POINTER_VAL" "releases/v2" "current stayed v2"
	echo "PASS test_recovery_cannot_resurrect_an_older_completed_operation"
}

test_recovery_status_observes_rollback_without_changing_intent() {
	test_setup_root
	use_mock_runtime
	make_context
	deploy_request "$CTX_REQ"
	deploy_request "$(make_static_request "$TEST_ROOT" "v2" "next")"
	machine_run "$(jq -c '.rollback = true' <<<"$CTX_REQ")"
	local before
	before="$(cat "${TEST_ROOT}/journal.json")"
	machine_run "$(jq -c '.action = "status" | .recovery = true' <<<"$CTX_REQ")"
	assert_eq "$(jq -r '.journal.rollback' <<<"$HOST_RESULT_JSON")" "true" "status observed rollback"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before" "journal unchanged after status"
	if machine_run "$(jq -c '.recovery = true' <<<"$CTX_REQ")"; then
		fail "recovery changed rollback intent"
	fi
	assert_contains "$LK_ERR" "rollback intent differs" "rollback intent error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before" "journal unchanged"
	echo "PASS test_recovery_status_observes_rollback_without_changing_intent"
}

test_recovery_requires_boolean_and_original_version() {
	test_setup_root
	use_mock_runtime
	make_context
	machine_run "$CTX_REQ"
	local before c
	before="$(cat "${TEST_ROOT}/journal.json")"
	for c in \
		"$(jq -c '.recovery = "yes"' <<<"$CTX_REQ")" \
		"$(jq -c '.recovery = true | .version = "other"' <<<"$CTX_REQ")"; do
		if machine_run "$c"; then
			fail "invalid recovery request accepted"
		fi
		assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before" "journal unchanged"
	done
	echo "PASS test_recovery_requires_boolean_and_original_version"
}

test_replanned_context_cannot_claim_original_operation
test_recovery_never_starts_an_absent_operation
test_recovery_cannot_resurrect_an_older_completed_operation
test_recovery_status_observes_rollback_without_changing_intent
test_recovery_requires_boolean_and_original_version
