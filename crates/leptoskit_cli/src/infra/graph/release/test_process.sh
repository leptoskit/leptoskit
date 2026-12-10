#!/usr/bin/env bash
# Executable adapter tests: real benign HTTP, synthetic Linux proc/systemd.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

FIXTURE_CHILD_PID=""
FIXTURE_PORT=""
PROC_TEST_COMMANDS=""
PROC_TEST_PID="17"
PROC_TEST_DROPS=""
PROC_TEST_RELEASE=""
PROC_TEST_SYSTEM=""
PROC_TEST_CONTRACT=""
PROC_TEST_TABLE=""

cleanup_process_fixture() {
	if [[ -n "${FIXTURE_CHILD_PID:-}" ]]; then
		kill "$FIXTURE_CHILD_PID" 2>/dev/null || true
		wait "$FIXTURE_CHILD_PID" 2>/dev/null || true
		FIXTURE_CHILD_PID=""
	fi
	test_teardown_root
}
trap cleanup_process_fixture EXIT

setup_process_fixture() {
	cleanup_process_fixture
	test_setup_root

	PROC_TEST_RELEASE="${TEST_ROOT}/releases/v1"
	PROC_TEST_SYSTEM="${TEST_ROOT}/systemd"
	mkdir -p "$PROC_TEST_RELEASE" "$PROC_TEST_SYSTEM"

	local port_file="${TEST_SCRATCH}/http.port"
	LEPTOS_SITE_ADDR="127.0.0.1:0" bash "${REL_DIR}/fixture_http.sh" >"$port_file" 2>/dev/null &
	FIXTURE_CHILD_PID=$!
	local i
	for ((i = 0; i < 100; i++)); do
		if [[ -s "$port_file" ]]; then
			break
		fi
		sleep 0.05
	done
	[[ -s "$port_file" ]] || fail "benign HTTP child did not report its binding"
	FIXTURE_PORT="$(head -n 1 "$port_file" | tr -d '[:space:]')"

	local data="fixture executable bytes"
	local sha len
	sha="$(lk_sha256_str "$data")"
	len="${#data}"
	printf '%s' "$data" >"${PROC_TEST_RELEASE}/backend"
	chmod 755 "${PROC_TEST_RELEASE}/backend"

	PROC_TEST_CONTRACT="$(jq -nc \
		--arg addr "127.0.0.1:${FIXTURE_PORT}" \
		--arg sha "$sha" \
		--argjson size "$len" \
		'{
			account: "fixture",
			address: $addr,
			address_env: "LEPTOS_SITE_ADDR",
			environment: {LEPTOS_SITE_ADDR: $addr},
			backend: {sha256: $sha, size: $size, mode: 493},
			health: "/healthz",
			ready: "/readyz",
			runtime: null
		}')"
	printf '%s' "$PROC_TEST_CONTRACT" >"${PROC_TEST_RELEASE}/process.json"

	LK_PROC_ROOT="${TEST_ROOT}/proc"
	mkdir -p "${LK_PROC_ROOT}/17/fd" "${LK_PROC_ROOT}/net"
	ln -s "${PROC_TEST_RELEASE}/backend" "${LK_PROC_ROOT}/17/exe"
	ln -s "socket:[1234]" "${LK_PROC_ROOT}/17/fd/3"
	printf '17 (fixture ) process) 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 42\n' >"${LK_PROC_ROOT}/17/stat"
	PROC_TEST_TABLE="${LK_PROC_ROOT}/net/tcp"
	printf 'header\n0: 0100007F:%04X 0 0A 0 0 0 0 0 1234\n' "$FIXTURE_PORT" >"$PROC_TEST_TABLE"

	PROC_TEST_COMMANDS="${TEST_SCRATCH}/commands.log"
	: >"$PROC_TEST_COMMANDS"
	PROC_TEST_PID="17"
	PROC_TEST_DROPS=""

	# Override process adapter hooks cleanly.
	proc_command() {
		printf '%s\n' "$*" >>"$PROC_TEST_COMMANDS"
		local arg
		for arg in "$@"; do
			if [[ "$arg" == "MainPID" ]]; then
				printf '%s\n' "$PROC_TEST_PID"
				return 0
			fi
			if [[ "$arg" == "DropInPaths" ]]; then
				printf '%s' "$PROC_TEST_DROPS"
				return 0
			fi
		done
		return 0
	}
	proc_lookup_account() {
		PROC_ACCT_UID="$(id -u)"
		PROC_ACCT_GID="1"
		return 0
	}
	proc_read_owned() {
		local path="$1"
		local out_file="$2"
		cp -- "$path" "$out_file" 2>/dev/null || {
			lk_fail "missing file"
			return 1
		}
	}
	proc_pause() {
		return 0
	}
	# Restore real proc_probe in case a prior test overrode it.
	proc_probe() {
		local port="$1"
		local endpoint="$2"
		local tmp_body
		tmp_body="$(mktemp "${TMPDIR:-/tmp}/lk-probe-XXXXXX")"
		local code=""
		if ! code="$(curl -sS --max-time 2 --connect-timeout 2 -o "$tmp_body" -w '%{http_code}' "http://127.0.0.1:${port}${endpoint}" 2>/dev/null)"; then
			rm -f -- "$tmp_body"
			lk_fail "candidate health/readiness response failed"
			return 1
		fi
		local size
		size="$(wc -c <"$tmp_body" | tr -d '[:space:]')"
		rm -f -- "$tmp_body"
		if [[ "$code" != "200" || "$size" -gt 65536 ]]; then
			lk_fail "candidate health/readiness response failed"
			return 1
		fi
		return 0
	}
}

install_unit_fixture() {
	local name path
	name="$(proc_name "$PROC_TEST_RELEASE")"
	path="${PROC_TEST_SYSTEM}/${name}"
	proc_unit "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" >"$path"
	printf '%s' "$path"
}

test_embedded_worker_loads_without_a_remote_module_installation() {
	local tmp_worker
	tmp_worker="$(mktemp "${TMPDIR:-/tmp}/lk-embed-XXXXXX")"
	{
		cat "${REL_DIR}/process.sh"
		printf '\n'
		cat "${REL_DIR}/instances.sh"
		printf '\n'
		cat "${REL_DIR}/host.sh"
	} >"$tmp_worker"
	LK_GRAPH_HOST_LIB_ONLY=1 bash -c '
		set -euo pipefail
		source "$1"
		declare -F proc_validate >/dev/null
		declare -F inst_validate >/dev/null
		declare -F machine_run_file >/dev/null
	' _ "$tmp_worker"
	rm -f -- "$tmp_worker"
	echo "PASS test_embedded_worker_loads_without_a_remote_module_installation"
}

test_observation_binds_both_real_http_probes_to_process_socket_and_bytes() {
	setup_process_fixture
	proc_observe "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" || fail "observe failed: ${LK_ERR}"
	assert_eq "$(jq -r '.starttime' <<<"$PROC_OBSERVATION_JSON")" "42" "starttime"
	assert_eq "$(jq -r '.socket_inode' <<<"$PROC_OBSERVATION_JSON")" "1234" "socket_inode"
	assert_eq "$(jq -r '.attestation' <<<"$PROC_OBSERVATION_JSON")" "absent" "attestation"
	echo "PASS test_observation_binds_both_real_http_probes_to_process_socket_and_bytes"
}

test_start_is_idempotent_and_never_restarts_another_release() {
	setup_process_fixture
	install_unit_fixture >/dev/null
	proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM" || fail "start 1 failed: ${LK_ERR}"
	proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM" || fail "start 2 failed: ${LK_ERR}"
	if grep -Eq '\b(restart|stop)\b' "$PROC_TEST_COMMANDS"; then
		fail "unexpected restart/stop in commands: $(cat "$PROC_TEST_COMMANDS")"
	fi
	local starts expected
	expected="$(proc_name "$PROC_TEST_RELEASE")"
	starts="$(awk '/systemctl start /{print $3}' "$PROC_TEST_COMMANDS" | sort -u)"
	assert_eq "$starts" "$expected" "started units"
	echo "PASS test_start_is_idempotent_and_never_restarts_another_release"
}

test_candidate_collision_fails_before_systemd_writes() {
	setup_process_fixture
	if proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM"; then
		fail "occupied port unexpectedly succeeded"
	fi
	assert_contains "$LK_ERR" "port is occupied" "port occupied error"
	assert_eq "$(ls -A "$PROC_TEST_SYSTEM")" "" "no systemd unit written"
	assert_eq "$(cat "$PROC_TEST_COMMANDS")" "" "no systemctl calls"
	echo "PASS test_candidate_collision_fails_before_systemd_writes"
}

test_changed_executable_fails_before_systemd_calls() {
	setup_process_fixture
	printf 'changed' >"${PROC_TEST_RELEASE}/backend"
	if proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM"; then
		fail "changed executable unexpectedly succeeded"
	fi
	assert_contains "$LK_ERR" "bytes differ" "changed executable error"
	assert_eq "$(cat "$PROC_TEST_COMMANDS")" "" "no systemctl calls"
	echo "PASS test_changed_executable_fails_before_systemd_calls"
}

test_substituted_process_and_socket_are_not_readiness() {
	setup_process_fixture
	rm -f "${LK_PROC_ROOT}/17/exe"
	ln -s "${PROC_TEST_RELEASE}/process.json" "${LK_PROC_ROOT}/17/exe"
	if proc_observe "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "substituted exe unexpectedly passed"
	fi
	rm -f "${LK_PROC_ROOT}/17/exe"
	ln -s "${PROC_TEST_RELEASE}/backend" "${LK_PROC_ROOT}/17/exe"
	local raw
	raw="$(cat "$PROC_TEST_TABLE")"
	printf '%s\n' "${raw//1234/9999}" >"$PROC_TEST_TABLE"
	if proc_observe "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "substituted socket inode unexpectedly passed"
	fi
	echo "PASS test_substituted_process_and_socket_are_not_readiness"
}

test_wildcard_socket_is_not_private_binding() {
	setup_process_fixture
	local raw
	raw="$(cat "$PROC_TEST_TABLE")"
	printf '%s\n' "${raw//0100007F/00000000}" >"$PROC_TEST_TABLE"
	if proc_observe "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "wildcard socket unexpectedly passed"
	fi
	echo "PASS test_wildcard_socket_is_not_private_binding"
}

test_restart_during_http_probe_rejected() {
	setup_process_fixture
	proc_probe() {
		local port="$1"
		local endpoint="$2"
		local code
		code="$(curl -sS --max-time 2 -o /dev/null -w '%{http_code}' "http://127.0.0.1:${port}${endpoint}")"
		[[ "$code" == "200" ]] || return 1
		PROC_TEST_PID="18"
		return 0
	}
	if proc_observe "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "restarted PID during probe unexpectedly passed"
	fi
	echo "PASS test_restart_during_http_probe_rejected"
}

test_enable_requires_fresh_readiness_and_stop_is_exact() {
	setup_process_fixture
	local name
	name="$(proc_name "$PROC_TEST_RELEASE")"
	proc_enable "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" || fail "enable failed: ${LK_ERR}"
	grep -qx "systemctl enable ${name}" "$PROC_TEST_COMMANDS" || fail "missing systemctl enable"
	: >"$PROC_TEST_COMMANDS"
	proc_stop "$PROC_TEST_RELEASE" || fail "stop failed: ${LK_ERR}"
	assert_eq "$(cat "$PROC_TEST_COMMANDS")" "$(printf 'systemctl stop %s\nsystemctl disable %s' "$name" "$name")" "exact stop commands"
	echo "PASS test_enable_requires_fresh_readiness_and_stop_is_exact"
}

test_failed_readiness_never_enables_boot() {
	setup_process_fixture
	PROC_TEST_CONTRACT="$(jq -c '.ready = "/absent"' <<<"$PROC_TEST_CONTRACT")"
	printf '%s' "$PROC_TEST_CONTRACT" >"${PROC_TEST_RELEASE}/process.json"
	if proc_enable "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "unready endpoint unexpectedly enabled"
	fi
	if grep -q 'enable' "$PROC_TEST_COMMANDS"; then
		fail "enable was called on failed readiness"
	fi
	echo "PASS test_failed_readiness_never_enables_boot"
}

test_unit_and_dropin_substitution_rejected() {
	setup_process_fixture
	local path
	path="$(install_unit_fixture)"
	printf 'unexpected' >"$path"
	if proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM"; then
		fail "substituted unit unexpectedly started"
	fi
	assert_contains "$LK_ERR" "unit differs" "unit differs error"

	install_unit_fixture >/dev/null
	PROC_TEST_DROPS="/unexpected.conf"
	if proc_start "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" host_atomic_file "$PROC_TEST_SYSTEM"; then
		fail "drop-in unexpectedly allowed"
	fi
	assert_contains "$LK_ERR" "drop-ins" "drop-ins error"
	echo "PASS test_unit_and_dropin_substitution_rejected"
}

test_explicit_address_and_unsupported_runtime_fail_closed() {
	setup_process_fixture
	local c
	for c in \
		"$(jq -c '.address_env = "BAD ENV"' <<<"$PROC_TEST_CONTRACT")" \
		"$(jq -c '.address = "0.0.0.0:12345"' <<<"$PROC_TEST_CONTRACT")" \
		"$(jq -c '.runtime = {socket: "/var/run/docker.sock"}' <<<"$PROC_TEST_CONTRACT")"; do
		if proc_validate "$c"; then
			fail "invalid contract accepted: ${c}"
		fi
	done
	echo "PASS test_explicit_address_and_unsupported_runtime_fail_closed"
}

test_custom_address_environment_is_preserved_in_unit() {
	setup_process_fixture
	PROC_TEST_CONTRACT="$(jq -c '.address_env = "PLAY_BIND" | .environment = {PLAY_BIND: .address}' <<<"$PROC_TEST_CONTRACT")"
	local unit addr
	unit="$(proc_unit "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT")"
	addr="$(jq -r '.address' <<<"$PROC_TEST_CONTRACT")"
	assert_contains "$unit" "Environment=PLAY_BIND=${addr}" "custom address env"
	assert_not_contains "$unit" "LEPTOS_SITE_ADDR" "no hardcoded LEPTOS_SITE_ADDR"

	PROC_TEST_CONTRACT="$(jq -c '.environment.PLAY_BIND = "127.0.0.1:1"' <<<"$PROC_TEST_CONTRACT")"
	if proc_validate "$PROC_TEST_CONTRACT"; then
		fail "mismatched listen env accepted"
	fi
	assert_contains "$LK_ERR" "listen environment differs" "listen env error"
	echo "PASS test_custom_address_environment_is_preserved_in_unit"
}

test_retirement_requires_owned_unit_but_tolerates_unstarted_candidate() {
	setup_process_fixture
	local name path
	name="$(proc_name "$PROC_TEST_RELEASE")"
	proc_stop_if_installed "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" "$PROC_TEST_SYSTEM" || fail "unstarted retire failed"
	assert_eq "$(cat "$PROC_TEST_COMMANDS")" "" "no commands for unstarted"

	path="$(install_unit_fixture)"
	printf 'foreign unit' >"$path"
	if proc_stop_if_installed "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" "$PROC_TEST_SYSTEM"; then
		fail "foreign unit unexpectedly stopped"
	fi
	assert_contains "$LK_ERR" "retiring application unit differs" "foreign unit error"
	assert_eq "$(cat "$PROC_TEST_COMMANDS")" "" "no commands for foreign unit"

	install_unit_fixture >/dev/null
	proc_stop_if_installed "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" "$PROC_TEST_SYSTEM" || fail "owned retire failed: ${LK_ERR}"
	assert_eq "$(tail -n 2 "$PROC_TEST_COMMANDS")" "$(printf 'systemctl stop %s\nsystemctl disable %s' "$name" "$name")" "owned retire commands"
	echo "PASS test_retirement_requires_owned_unit_but_tolerates_unstarted_candidate"
}

test_comma_separated_origin_and_cidr_settings_remain_literal() {
	setup_process_fixture
	PROC_TEST_CONTRACT="$(jq -c '.environment.PLAY_ORIGINS = "https://leptoskit.dev,https://play.leptoskit.dev" | .environment.PLAY_CIDRS = "127.0.0.1/32,10.0.0.0/8"' <<<"$PROC_TEST_CONTRACT")"
	local unit
	unit="$(proc_unit "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT")"
	assert_contains "$unit" "Environment=PLAY_CIDRS=127.0.0.1/32,10.0.0.0/8" "literal CIDR"

	PROC_TEST_CONTRACT="$(jq -c '.environment.PLAY_ORIGINS = "value\nExecStart=/foreign"' <<<"$PROC_TEST_CONTRACT")"
	if proc_unit "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT" >/dev/null; then
		fail "newline in env unexpectedly accepted"
	fi
	assert_contains "$LK_ERR" "printable Unicode" "newline rejected"
	echo "PASS test_comma_separated_origin_and_cidr_settings_remain_literal"
}

test_root_identity_is_never_accepted() {
	setup_process_fixture
	proc_lookup_account() {
		PROC_ACCT_UID="0"
		PROC_ACCT_GID="0"
	}
	if proc_check "$PROC_TEST_RELEASE" "$PROC_TEST_CONTRACT"; then
		fail "root account unexpectedly accepted"
	fi
	assert_contains "$LK_ERR" "must not be root" "root rejected"
	echo "PASS test_root_identity_is_never_accepted"
}

test_embedded_worker_loads_without_a_remote_module_installation
test_observation_binds_both_real_http_probes_to_process_socket_and_bytes
test_start_is_idempotent_and_never_restarts_another_release
test_candidate_collision_fails_before_systemd_writes
test_changed_executable_fails_before_systemd_calls
test_substituted_process_and_socket_are_not_readiness
test_wildcard_socket_is_not_private_binding
test_restart_during_http_probe_rejected
test_enable_requires_fresh_readiness_and_stop_is_exact
test_failed_readiness_never_enables_boot
test_unit_and_dropin_substitution_rejected
test_explicit_address_and_unsupported_runtime_fail_closed
test_custom_address_environment_is_preserved_in_unit
test_retirement_requires_owned_unit_but_tolerates_unstarted_candidate
test_comma_separated_origin_and_cidr_settings_remain_literal
test_root_identity_is_never_accepted
