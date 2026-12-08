#!/usr/bin/env bash
# Private graph hosts use the real worker with deterministic process adapters.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

PRIV_SYSTEM=""
PRIV_QUERIES=""
PRIV_LOADED="not-found"
PRIV_ACTIVE="inactive"
PRIV_PID="0"

setup_private_fixture() {
	test_setup_root
	use_mock_processes
	PRIV_SYSTEM="${TEST_ROOT}/system"
	mkdir -m 700 "$PRIV_SYSTEM"
	PRIV_QUERIES="${TEST_SCRATCH}/priv-queries.log"
	: >"$PRIV_QUERIES"
	PRIV_LOADED="not-found"
	PRIV_ACTIVE="inactive"
	PRIV_PID="0"
	HOST_EDGE_USER_SET=0

	linux_command() {
		if [[ "${1:-}" != "systemctl" || "${2:-}" != "show" || "${3:-}" != "--property=LoadState,ActiveState,MainPID" ]]; then
			fail "unexpected private command: $*"
		fi
		printf '%s\n' "$*" >>"$PRIV_QUERIES"
		printf 'LoadState=%s\nActiveState=%s\nMainPID=%s\n' "$PRIV_LOADED" "$PRIV_ACTIVE" "$PRIV_PID"
	}
	runtime_preflight() { linux_private_preflight "$1" "$PRIV_SYSTEM"; }
	runtime_candidate() { linux_candidate "$@"; }
	runtime_restart() { linux_restart "$@"; }
	runtime_active() { linux_active "$@"; }
	runtime_stop() { linux_stop "$1" "$PRIV_SYSTEM"; }
	machine_fault() {
		if [[ -n "$FAULT_POINT" && "$1" == "$FAULT_POINT" ]]; then
			return 99
		fi
		return 0
	}
}

make_private_request() {
	local version="${1:-v1}"
	local body="${2:-one}"
	local unit="${3:-services.compiler}"
	local req host op
	req="$(make_exec_request "$TEST_ROOT" "$version" "$body" "$unit")"
	req="$(jq -c '
		.host += {
			edge: null,
			edge_sha256: null,
			caddy_sha256: null,
			caddy_version: null,
			routes: {},
			trust: {prerequisites: {}, tunnel: null, architecture: "x86_64"}
		}
		| del(.caddy)
	' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$(jq -ncS --arg v "$version" --argjson h "$host" '[$v, $h]')")"
	jq -c --arg op "$op" '.operation = $op' <<<"$req"
}

test_private_update_and_rollback_never_start_an_edge() {
	setup_private_fixture
	local first r1 edge
	first="$(make_private_request)"
	r1="${TEST_ROOT}/units/services.compiler/releases/v1"
	deploy_request "$first"
	deploy_request "$(make_private_request "v2" "two")"
	deploy_request "$(jq -c '.rollback = true' <<<"$first")"

	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "complete"
	assert_eq "$(jq -c 'keys | sort' "${TEST_RT_DIR}/running.json")" "$(jq -nc --arg a "$r1" '[$a]')" "v1 running"
	assert_eq "$(jq -c 'sort' "${TEST_RT_DIR}/enabled.json")" "$(jq -nc --arg a "$r1" '[$a]')" "v1 enabled"
	jq -e '.observations["services.compiler"] != null' <<<"$HOST_RESULT_JSON" >/dev/null || fail "missing observation"

	for edge in "${TEST_ROOT}/edge/releases"/*; do
		local names
		names="$(find "$edge" -mindepth 1 -maxdepth 1 -exec basename {} \; | LC_ALL=C sort | tr '\n' ' ')"
		assert_eq "${names% }" "config.json template.json" "edge dir members"
		assert_eq "$(cat "${edge}/config.json")" "null" "null edge config"
	done
	assert_eq "$HOST_EDGE_USER_SET" "0" "edge user never looked up"
	[[ -s "$PRIV_QUERIES" ]] || fail "private preflight did not query systemd"
	echo "PASS test_private_update_and_rollback_never_start_an_edge"
}

test_selected_private_update_preserves_other_process_and_history() {
	setup_private_fixture
	local first other other_rel other_contract other_j before_j mark
	first="$(make_private_request)"
	other="$(make_private_request "other" "other" "services.worker")"
	deploy_request "$first"
	deploy_request "$other"

	other_rel="${TEST_ROOT}/units/services.worker/releases/other"
	other_contract="$(jq -cS --arg r "$other_rel" '.[$r]' "${TEST_RT_DIR}/running.json")"
	other_j="${TEST_ROOT}/units/services.worker/journal.json"
	before_j="$(cat "$other_j")"
	mark="$(wc -l <"${TEST_RT_DIR}/events.tsv" | tr -d '[:space:]')"

	deploy_request "$(make_private_request "v2" "two")"
	deploy_request "$(jq -c '.rollback = true' <<<"$first")"

	assert_eq "$(jq -cS --arg r "$other_rel" '.[$r]' "${TEST_RT_DIR}/running.json")" "$other_contract" "worker contract preserved"
	assert_eq "$(cat "$other_j")" "$before_j" "worker journal preserved"
	jq -e --arg r "$other_rel" 'index($r) != null' "${TEST_RT_DIR}/enabled.json" >/dev/null || fail "worker disabled"
	if tail -n +"$((mark + 1))" "${TEST_RT_DIR}/events.tsv" | grep -Fq "$other_rel"; then
		fail "worker touched during compiler update"
	fi
	echo "PASS test_selected_private_update_preserves_other_process_and_history"
}

test_private_runtime_failure_restores_previous_process() {
	setup_private_fixture
	deploy_request "$(make_private_request)"
	local req r1
	req="$(make_private_request "v2" "two")"
	r1="${TEST_ROOT}/units/services.compiler/releases/v1"
	machine_fault() {
		if [[ "$1" == "after_restart" ]]; then
			RT_PROC_REJECTED="v2"
		fi
		return 0
	}
	machine_run "$req"
	if machine_run "$(jq -c '.action = "activate"' <<<"$req")"; then
		fail "rejected v2 activated"
	fi
	assert_contains "$LK_ERR" "application readiness failed" "readiness error"
	assert_eq "$(jq -c 'keys | sort' "${TEST_RT_DIR}/running.json")" "$(jq -nc --arg a "$r1" '[$a]')" "v1 restored"
	host_pointer "${TEST_ROOT}/units/services.compiler/current"
	assert_eq "$HOST_POINTER_VAL" "releases/v1" "pointer restored to v1"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "journal reverted"
	echo "PASS test_private_runtime_failure_restores_previous_process"
}

test_private_recovery_at_every_promotion_phase() {
	setup_private_fixture
	local points=(installing installed:services.compiler candidates_started prepared before_units switched:services.compiler before_edge after_edge after_restart before_retirement after_retirement complete)
	local idx=0 point prev req rc
	for point in "${points[@]}"; do
		prev="$(make_private_request "base${idx}" "previous")"
		deploy_request "$prev"
		req="$(make_private_request "next${idx}" "next")"
		FAULT_POINT="$point"
		rc=0
		deploy_request "$req" || rc=$?
		FAULT_POINT=""
		assert_eq "$rc" "99" "faulted at ${point}"
		deploy_request "$req"
		assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "recovered at ${point}"
		assert_eq "$(jq -c 'keys | sort' "${TEST_RT_DIR}/running.json")" "$(jq -nc --arg a "${TEST_ROOT}/units/services.compiler/releases/next${idx}" '[$a]')" "next running"
		idx=$((idx + 1))
	done
	echo "PASS test_private_recovery_at_every_promotion_phase"
}

test_private_declaration_rejects_edge_inputs_and_nonexecutables() {
	local expr
	for expr in \
		'.host.routes = "unexpected"' \
		'.host.caddy_sha256 = "unexpected"' \
		'.host.caddy_version = "unexpected"' \
		'.host.edge_sha256 = "unexpected"' \
		'.caddy = "unexpected"' \
		'.host.trust.prerequisites = {"/etc/leptoskit/cert": "pin"}' \
		'.host.trust.tunnel = {unit: "other.service"}' \
		'.host.executables = {}'; do
		setup_private_fixture
		local req
		req="$(make_private_request | jq -c "$expr")"
		if machine_run "$req"; then
			fail "invalid private declaration accepted: ${expr}"
		fi
		[[ ! -e "${TEST_ROOT}/journal.json" ]] || fail "journal created for ${expr}"
		[[ ! -s "${TEST_RT_DIR}/events.tsv" ]] || fail "events recorded for ${expr}"
		[[ ! -s "$PRIV_QUERIES" ]] || fail "queries run for ${expr}"
	done
	echo "PASS test_private_declaration_rejects_edge_inputs_and_nonexecutables"
}

test_private_metadata_cannot_gain_a_runtime_after_prepare() {
	local target
	for target in caddy config mode; do
		setup_private_fixture
		local req tx edge
		req="$(make_private_request "private${target}")"
		machine_run "$req"
		tx="$(jq -r '.transaction' "${TEST_ROOT}/journal.json")"
		edge="${TEST_ROOT}/edge/releases/${tx}"
		case "$target" in
		caddy) printf 'unrequested' >"${edge}/caddy" ;;
		config) printf '{}' >"${edge}/config.json" ;;
		mode) chmod 600 "${edge}/template.json" ;;
		esac
		if machine_run "$(jq -c '.action = "activate"' <<<"$req")"; then
			fail "tampered private edge ${target} activated"
		fi
		host_pointer "${TEST_ROOT}/units/services.compiler/current"
		assert_eq "$HOST_POINTER_VAL" "" "no current pointer"
		assert_eq "$(jq -c '.' "${TEST_RT_DIR}/enabled.json")" "[]" "nothing enabled"
	done
	echo "PASS test_private_metadata_cannot_gain_a_runtime_after_prepare"
}

test_public_private_role_change_requires_a_separate_migration() {
	setup_private_fixture
	deploy_request "$(make_private_request)"
	local req before_j before_ev
	req="$(make_exec_request "$TEST_ROOT" "public" "public")"
	req="$(jq -c '.host.trust = {prerequisites: {}, tunnel: null}' <<<"$req")"
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
	if machine_run "$req"; then
		fail "private host accepted public role change"
	fi
	assert_contains "$LK_ERR" "shared edge routes" "role change error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	echo "PASS test_public_private_role_change_requires_a_separate_migration"
}

test_public_host_cannot_silently_become_private() {
	test_setup_root
	use_mock_runtime
	use_mock_processes
	deploy_request "$(make_exec_request "$TEST_ROOT")"
	PRIV_SYSTEM="${TEST_ROOT}/system"
	mkdir -m 700 "$PRIV_SYSTEM"
	PRIV_QUERIES="${TEST_SCRATCH}/priv-queries.log"
	: >"$PRIV_QUERIES"
	linux_command() {
		printf 'LoadState=not-found\nActiveState=inactive\nMainPID=0\n'
	}
	runtime_preflight() { linux_private_preflight "$1" "$PRIV_SYSTEM"; }
	local before_j before_ev
	before_j="$(cat "${TEST_ROOT}/journal.json")"
	before_ev="$(cat "${TEST_RT_DIR}/events.tsv")"
	if machine_run "$(make_private_request "private" "private")"; then
		fail "public host silently became private"
	fi
	assert_contains "$LK_ERR" "shared edge routes" "public->private error"
	assert_eq "$(cat "${TEST_ROOT}/journal.json")" "$before_j" "journal unchanged"
	assert_eq "$(cat "${TEST_RT_DIR}/events.tsv")" "$before_ev" "events unchanged"
	echo "PASS test_public_host_cannot_silently_become_private"
}

test_private_preflight_rejects_existing_or_loaded_public_unit() {
	setup_private_fixture
	local host_file="${TEST_SCRATCH}/priv-host.json"
	make_private_request | jq -c '.host' >"$host_file"
	local svc path
	svc="$(linux_service "$host_file")"
	path="${PRIV_SYSTEM}/${svc}"
	printf 'unrelated existing unit' >"$path"
	if runtime_preflight "$host_file"; then
		fail "existing edge unit accepted"
	fi
	assert_contains "$LK_ERR" "existing edge unit" "existing unit error"
	rm -f -- "$path"

	local triple
	for triple in "loaded|inactive|0" "not-found|active|123" "not-found|inactive|123"; do
		PRIV_LOADED="${triple%%|*}"
		local rest="${triple#*|}"
		PRIV_ACTIVE="${rest%%|*}"
		PRIV_PID="${rest#*|}"
		if runtime_preflight "$host_file"; then
			fail "loaded/active edge unit accepted (${triple})"
		fi
		assert_contains "$LK_ERR" "loaded or active edge unit" "loaded/active error"
	done
	[[ ! -s "${TEST_RT_DIR}/events.tsv" ]] || fail "unexpected process events"
	echo "PASS test_private_preflight_rejects_existing_or_loaded_public_unit"
}

test_linux_private_preflight_does_not_require_an_edge_account() {
	setup_private_fixture
	local host_file="${TEST_SCRATCH}/priv-linux-host.json"
	make_private_request | jq -c '.host' >"$host_file"
	lk_platform() { echo "linux"; }
	lk_euid() { echo "0"; }
	lk_arch() { echo "x86_64"; }
	linux_lookup_edge_user() { fail "edge account requested"; }
	LK_SYSTEMD_DIR="$PRIV_SYSTEM"
	linux_preflight "$host_file" || fail "linux private preflight failed: ${LK_ERR}"
	assert_eq "$HOST_EDGE_USER_SET" "0" "edge user not set"
	echo "PASS test_linux_private_preflight_does_not_require_an_edge_account"
}

test_private_update_and_rollback_never_start_an_edge
test_selected_private_update_preserves_other_process_and_history
test_private_runtime_failure_restores_previous_process
test_private_recovery_at_every_promotion_phase
test_private_declaration_rejects_edge_inputs_and_nonexecutables
test_private_metadata_cannot_gain_a_runtime_after_prepare
test_public_private_role_change_requires_a_separate_migration
test_public_host_cannot_silently_become_private
test_private_preflight_rejects_existing_or_loaded_public_unit
test_linux_private_preflight_does_not_require_an_edge_account
