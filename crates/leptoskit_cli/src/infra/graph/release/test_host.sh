#!/usr/bin/env bash
# Cheap deterministic tests: executes the production host state machine.

set -euo pipefail

# shellcheck source=./lib_test.sh
source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)/lib_test.sh"

current_docs() {
	host_pointer "${TEST_ROOT}/units/frontends.docs/current"
	printf '%s' "$HOST_POINTER_VAL"
}

test_install_activate_retry_and_rollback() {
	test_setup_root
	use_mock_runtime
	local first second rb
	first="$(make_static_request "$TEST_ROOT")"
	deploy_request "$first"
	assert_eq "$(jq -r '.phase' <<<"$HOST_RESULT_JSON")" "complete" "first complete"
	second="$(make_static_request "$TEST_ROOT" "v2" "second")"
	deploy_request "$second"
	assert_eq "$(current_docs)" "releases/v2" "current v2"
	rb="$(jq -c '.rollback = true' <<<"$first")"
	deploy_request "$rb"
	assert_eq "$(current_docs)" "releases/v1" "rollback v1"
	deploy_request "$rb"
	assert_eq "$(current_docs)" "releases/v1" "retry rollback v1"
	echo "PASS test_install_activate_retry_and_rollback"
}

test_restrictive_installer_umask_preserves_declared_public_modes() {
	test_setup_root
	use_mock_runtime
	local req host op
	req="$(make_static_request "$TEST_ROOT")"
	req="$(jq -c '
		.host.units["frontends.docs"].nested = {kind: "directory", mode: 493}
		| .host.units["frontends.docs"]["nested/page.html"] = .host.units["frontends.docs"]["index.html"]
		| .files["frontends.docs/nested/page.html"] = .files["frontends.docs/index.html"]
	' <<<"$req")"
	host="$(jq -cS '.host' <<<"$req")"
	op="$(lk_sha256_str "$(jq -ncS --argjson h "$host" '["v1", $h]')")"
	req="$(jq -c --arg op "$op" '.operation = $op' <<<"$req")"

	local old_umask
	old_umask="$(umask)"
	umask 077
	deploy_request "$req"
	umask "$old_umask"

	local p mode
	for p in \
		"units" \
		"units/frontends.docs" \
		"units/frontends.docs/releases" \
		"units/frontends.docs/releases/v1/assets" \
		"units/frontends.docs/releases/v1/assets/nested"; do
		lk_lstat_fields "${TEST_ROOT}/${p}"
		mode="$ST_MODE_OCT"
		assert_eq "$mode" "755" "mode of ${p}"
	done
	echo "PASS test_restrictive_installer_umask_preserves_declared_public_modes"
}

test_readiness_failure_keeps_previous() {
	test_setup_root
	use_mock_runtime
	deploy_request "$(make_static_request "$TEST_ROOT")"
	RT_READY=0
	if deploy_request "$(make_static_request "$TEST_ROOT" "v2" "second")"; then
		fail "unready candidate succeeded"
	fi
	assert_eq "$(current_docs)" "releases/v1" "kept v1"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "journal reverted"
	RT_READY=1
	deploy_request "$(make_static_request "$TEST_ROOT" "v3" "corrected")"
	assert_eq "$(current_docs)" "releases/v3" "activated v3"
	echo "PASS test_readiness_failure_keeps_previous"
}

test_active_failure_restores_previous() {
	test_setup_root
	use_mock_runtime
	deploy_request "$(make_static_request "$TEST_ROOT")"
	RT_REJECTED_VERSIONS="v2"
	if deploy_request "$(make_static_request "$TEST_ROOT" "v2" "second")"; then
		fail "rejected active version succeeded"
	fi
	assert_eq "$(current_docs)" "releases/v1" "restored v1"
	assert_eq "$(jq -r '.phase' "${TEST_ROOT}/journal.json")" "reverted" "journal reverted"
	echo "PASS test_active_failure_restores_previous"
}

test_failed_restoration_retains_nonterminal_journal() {
	test_setup_root
	use_mock_runtime
	deploy_request "$(make_static_request "$TEST_ROOT")"
	RT_REJECTED_VERSIONS="v1 v2"
	local second
	second="$(make_static_request "$TEST_ROOT" "v2" "second")"
	if deploy_request "$second"; then
		fail "double rejection unexpectedly succeeded"
	fi
	assert_eq "$(current_docs)" "releases/v1" "pointer at v1"
	local ph
	ph="$(jq -r '.phase' "${TEST_ROOT}/journal.json")"
	assert_ne "$ph" "complete" "not complete"
	assert_ne "$ph" "reverted" "not reverted"
	if deploy_request "$(make_static_request "$TEST_ROOT" "v3" "third")"; then
		fail "v3 stole nonterminal journal"
	fi
	RT_REJECTED_VERSIONS=""
	deploy_request "$second"
	assert_eq "$(current_docs)" "releases/v2" "retried v2 succeeded"
	echo "PASS test_failed_restoration_retains_nonterminal_journal"
}

test_same_version_different_bytes() {
	test_setup_root
	use_mock_runtime
	deploy_request "$(make_static_request "$TEST_ROOT")"
	if deploy_request "$(make_static_request "$TEST_ROOT" "v1" "substituted")"; then
		fail "same version different bytes succeeded"
	fi
	assert_eq "$(current_docs)" "releases/v1" "kept v1"
	echo "PASS test_same_version_different_bytes"
}

test_substituted_copy_never_activates() {
	test_setup_root
	use_mock_runtime
	local req bad_b64
	req="$(make_static_request "$TEST_ROOT")"
	bad_b64="$(printf '%s' "substituted" | base64 | tr -d '\r\n')"
	req="$(jq -c --arg b "$bad_b64" '.files["frontends.docs/index.html"] = $b' <<<"$req")"
	if deploy_request "$req"; then
		fail "substituted copy succeeded"
	fi
	assert_eq "$(current_docs)" "" "no current pointer"
	deploy_request "$(make_static_request "$TEST_ROOT" "v2" "corrected")"
	assert_eq "$(current_docs)" "releases/v2" "corrected v2 succeeded"
	echo "PASS test_substituted_copy_never_activates"
}

test_changed_installed_bytes_blocks_activation_and_rollback() {
	test_setup_root
	use_mock_runtime
	local first
	first="$(make_static_request "$TEST_ROOT")"
	deploy_request "$first"
	deploy_request "$(make_static_request "$TEST_ROOT" "v2" "second")"
	printf 'bad' >"${TEST_ROOT}/units/frontends.docs/releases/v1/assets/index.html"
	if deploy_request "$(jq -c '.rollback = true' <<<"$first")"; then
		fail "rollback succeeded despite tampered bytes"
	fi
	assert_eq "$(current_docs)" "releases/v2" "stayed at v2"
	echo "PASS test_changed_installed_bytes_blocks_activation_and_rollback"
}

test_extra_member_and_mode_change() {
	local change
	for change in extra mode; do
		test_setup_root
		use_mock_runtime
		local req assets
		req="$(make_static_request "$TEST_ROOT")"
		machine_run "$req"
		assets="${TEST_ROOT}/units/frontends.docs/releases/v1/assets"
		if [[ "$change" == "extra" ]]; then
			printf 'extra' >"${assets}/extra"
		else
			chmod 600 "${assets}/index.html"
		fi
		if machine_run "$(jq -c '.action = "activate"' <<<"$req")"; then
			fail "${change} change unexpectedly activated"
		fi
	done
	echo "PASS test_extra_member_and_mode_change"
}

test_runtime_prerequisites_fail_before_mutation() {
	test_setup_root
	use_mock_runtime
	RT_PINNED=0
	if machine_run "$(make_static_request "$TEST_ROOT")"; then
		fail "unpinned prerequisites succeeded"
	fi
	assert_eq "$(ls -A "$TEST_ROOT")" "" "no files created in root"
	echo "PASS test_runtime_prerequisites_fail_before_mutation"
}

test_foreign_operation_and_concurrent_lock() {
	test_setup_root
	use_mock_runtime
	local req
	req="$(make_static_request "$TEST_ROOT")"
	machine_run "$req"
	if machine_run "$(make_static_request "$TEST_ROOT" "v2")"; then
		fail "foreign operation stole prepared lock"
	fi

	# Hold real OS flock on operation.lock from a separate process.
	local hold_ready="${TEST_SCRATCH}/hold.ready"
	mkfifo "$hold_ready"
	perl -MFcntl=:flock -e '
		$| = 1;
		open my $fh, "+<", $ARGV[0] or die;
		flock($fh, LOCK_EX | LOCK_NB) or die;
		print "LOCKED\n";
		close STDOUT;
		$SIG{TERM} = sub { exit 0 };
		while (1) {
			select(undef, undef, undef, 0.25);
			exit 0 if getppid() == 1;
		}
	' "${TEST_ROOT}/operation.lock" </dev/null >"$hold_ready" 2>/dev/null &
	local hold_pid=$!
	local sig=""
	IFS= read -r sig <"$hold_ready"
	assert_eq "$sig" "LOCKED" "holder acquired flock"

	if machine_run "$req"; then
		kill "$hold_pid" 2>/dev/null || true
		wait "$hold_pid" 2>/dev/null || true
		fail "machine_run bypassed active flock"
	fi
	kill "$hold_pid" 2>/dev/null || true
	wait "$hold_pid" 2>/dev/null || true
	echo "PASS test_foreign_operation_and_concurrent_lock"
}

test_docs_only_preserves_unselected_service_tree_and_history() {
	test_setup_root
	use_mock_runtime
	local svc="${TEST_ROOT}/units/services.compiler"
	mkdir -p "$svc"
	printf 'untouched history' >"${svc}/journal.json"
	printf 'running' >"${svc}/process-state"
	deploy_request "$(make_static_request "$TEST_ROOT")"
	assert_eq "$(cat "${svc}/journal.json")" "untouched history" "service journal untouched"
	assert_eq "$(cat "${svc}/process-state")" "running" "service state untouched"
	echo "PASS test_docs_only_preserves_unselected_service_tree_and_history"
}

test_interruptions_recover_without_false_history() {
	local point
	for point in installing installed:frontends.docs prepared before_units switched:frontends.docs before_edge after_edge after_restart complete; do
		test_setup_root
		use_mock_runtime
		local target="${TEST_ROOT}/${point//:/-}"
		mkdir "$target"
		local first second
		first="$(make_static_request "$target")"
		deploy_request "$first"
		second="$(make_static_request "$target" "v2" "second")"

		FAULT_POINT="$point"
		local rc=0
		deploy_request "$second" || rc=$?
		FAULT_POINT=""
		assert_eq "$rc" "99" "fault interrupted at ${point}"

		local jver jph
		jver="$(jq -r '.version' "${target}/journal.json")"
		jph="$(jq -r '.phase' "${target}/journal.json")"
		if [[ "$point" != "complete" ]]; then
			if [[ "$jver" == "v2" && "$jph" == "complete" ]]; then
				fail "false complete history at ${point}"
			fi
		fi
		deploy_request "$second"
		host_pointer "${target}/units/frontends.docs/current"
		assert_eq "$HOST_POINTER_VAL" "releases/v2" "recovered from ${point}"
	done
	echo "PASS test_interruptions_recover_without_false_history"
}

test_changed_runtime_edge_and_manifest_bindings() {
	test_setup_root
	use_mock_runtime
	local req c
	req="$(make_static_request "$TEST_ROOT")"
	machine_run "$req"
	for c in \
		"$(jq -c '.host.edge = {changed: true} | .action = "activate"' <<<"$req")" \
		"$(jq -c '.host.caddy_sha256 = "0000000000000000000000000000000000000000000000000000000000000000" | .action = "activate"' <<<"$req")" \
		"$(jq -c '.host.trust = {host_key: "changed"} | .action = "activate"' <<<"$req")"; do
		if machine_run "$c"; then
			fail "changed binding activated"
		fi
	done
	assert_eq "$(current_docs)" "" "no pointer activated"
	echo "PASS test_changed_runtime_edge_and_manifest_bindings"
}

test_systemd_masks() {
	test_setup_root
	local mask="${TEST_ROOT}/10-timeout-abort.conf"
	local second="${TEST_ROOT}/20-disabled.conf"
	ln -s "/dev/null" "$mask"
	ln -s "/dev/null" "$second"
	proc_masked_dropins "" || fail "empty dropins failed"
	proc_masked_dropins "${mask} ${second}"$'\n' || fail "valid null masks failed"

	local active="${TEST_ROOT}/active.conf"
	local alias="${TEST_ROOT}/alias.conf"
	local rel="${TEST_ROOT}/relative.conf"
	printf '[Service]\nUser=root\n' >"$active"
	ln -s "$active" "$alias"
	ln -s "../../../dev/null" "$rel"
	local bad
	for bad in "$active" "$alias" "$rel" "${TEST_ROOT}/missing.conf" "relative.conf" "${mask} ${active}"; do
		if proc_masked_dropins "$bad"; then
			fail "unsafe dropin accepted: ${bad}"
		fi
	done
	local bad_utf8="${TEST_SCRATCH}/bad-utf8"
	printf '\xff' >"$bad_utf8"
	if proc_masked_dropins_file "$bad_utf8"; then
		fail "non-utf8 dropin accepted"
	fi

	chmod 777 "$TEST_ROOT"
	if proc_masked_dropins "$mask"; then
		fail "world-writable parent accepted"
	fi
	chmod 700 "$TEST_ROOT"
	local dir_alias="${TEST_ROOT}/alias"
	ln -s "$TEST_ROOT" "$dir_alias"
	if proc_masked_dropins "${dir_alias}/10-timeout-abort.conf"; then
		fail "aliased parent accepted"
	fi

	local real_euid
	real_euid="$(id -u)"
	lk_euid() { echo $((real_euid + 1)); }
	if proc_masked_dropins "$mask"; then
		lk_euid() { id -u; }
		fail "foreign-owned mask accepted"
	fi
	lk_euid() { id -u; }

	# First release recovery stops a unit with a verified /dev/null mask.
	local host_file="${TEST_SCRATCH}/mask-host.json"
	printf '{"root":"/var/lib/leptoskit/example","edge":{}}\n' >"$host_file"
	local svc
	svc="$(linux_service "$host_file")"
	linux_unit "$host_file" >"${TEST_ROOT}/${svc}"
	local cmds_log="${TEST_SCRATCH}/mask-cmds.log"
	: >"$cmds_log"
	linux_command() {
		printf '%s\n' "$*" >>"$cmds_log"
		if [[ "$*" == *"DropInPaths"* ]]; then
			printf '%s\n' "$mask"
		fi
		return 0
	}
	linux_stop "$host_file" "$TEST_ROOT" || fail "linux_stop with valid mask failed: ${LK_ERR}"
	assert_eq "$(tail -n 2 "$cmds_log")" "$(printf 'systemctl stop %s\nsystemctl disable %s' "$svc" "$svc")" "stop commands"
	echo "PASS test_systemd_masks"
}

test_active_edge_startup() {
	test_setup_root
	local host_file="${TEST_SCRATCH}/active-host.json"
	printf '{"root":"/var/lib/leptoskit/example","edge":{"apps":{}}}\n' >"$host_file"

	# 1. Waits for systemd executor to become owned caddy process.
	local pause_count=0 id_calls=0 probe_calls=0 probe_port="" probe_tls=""
	linux_owns_listener() { return 0; }
	linux_probe() {
		probe_calls=$((probe_calls + 1))
		probe_port="$3"
		probe_tls="$4"
		return 0
	}
	linux_pause() { pause_count=$((pause_count + 1)); }
	linux_active_identity() {
		id_calls=$((id_calls + 1))
		if [[ "$id_calls" -le 2 ]]; then
			lk_fail "not execed yet"
			return 1
		fi
		LINUX_ACTIVE_PID="17"
		LINUX_ACTIVE_START="42"
		return 0
	}
	linux_active "$host_file" "{}" || fail "active wait failed: ${LK_ERR}"
	assert_eq "$pause_count" "2" "pause count"
	assert_eq "$id_calls" "4" "identity call count"
	assert_eq "$probe_calls" "1" "probe call count"
	assert_eq "$probe_port" "8088" "probe port"
	assert_eq "$probe_tls" "0" "probe tls"

	# 2. Foreign binary or account never counts as ready.
	pause_count=0
	probe_calls=0
	linux_active_identity() {
		lk_fail "foreign binary or UID"
		return 1
	}
	if linux_active "$host_file" "{}"; then
		fail "foreign binary passed active"
	fi
	assert_contains "$LK_ERR" "did not become ready" "active fail msg"
	assert_eq "$pause_count" "29" "29 pauses"
	assert_eq "$probe_calls" "0" "probe not called"

	# 3. Process replacement during probe must pass a fresh observation.
	pause_count=0
	id_calls=0
	probe_calls=0
	linux_active_identity() {
		id_calls=$((id_calls + 1))
		LINUX_ACTIVE_PID="17"
		if [[ "$id_calls" -eq 1 ]]; then
			LINUX_ACTIVE_START="42"
		else
			LINUX_ACTIVE_START="43"
		fi
		return 0
	}
	linux_active "$host_file" "{}" || fail "fresh observation failed: ${LK_ERR}"
	assert_eq "$pause_count" "1" "1 pause on replacement"
	assert_eq "$probe_calls" "2" "2 probes on replacement"

	# 4. Continuous replacement or wrong route never passes.
	id_calls=0
	linux_active_identity() {
		id_calls=$((id_calls + 1))
		LINUX_ACTIVE_PID="17"
		LINUX_ACTIVE_START="$id_calls"
		return 0
	}
	if linux_active "$host_file" "{}"; then
		fail "continuous replacement passed"
	fi
	assert_contains "$LK_ERR" "did not become ready" "continuous replacement err"

	linux_active_identity() {
		LINUX_ACTIVE_PID="17"
		LINUX_ACTIVE_START="42"
		return 0
	}
	linux_probe() {
		lk_fail "wrong route body"
		return 1
	}
	if linux_active "$host_file" "{}"; then
		fail "wrong route passed"
	fi
	assert_contains "$LK_ERR" "did not become ready" "wrong route err"
	echo "PASS test_active_edge_startup"
}

test_service_lifecycle() {
	test_setup_root
	local host_file="${TEST_SCRATCH}/svc-host.json"
	printf '{"root":"/var/lib/leptoskit/example","edge":{}}\n' >"$host_file"
	local cmds_log="${TEST_SCRATCH}/svc-cmds.log"
	: >"$cmds_log"
	linux_install_service() { return 0; }
	linux_command() {
		printf '%s\n' "$*" >>"$cmds_log"
		return 0
	}
	linux_restart "$host_file" || fail "restart failed: ${LK_ERR}"
	local unit="leptoskit-edge-example.service"
	assert_eq "$(cat "$cmds_log")" "$(printf 'systemctl enable %s\nsystemctl restart %s\nsystemctl is-active --quiet %s' "$unit" "$unit" "$unit")" "restart commands"

	: >"$cmds_log"
	local sysdir="${TEST_SCRATCH}/sys"
	mkdir -m 700 "$sysdir"
	linux_stop "$host_file" "$sysdir" || fail "uninstalled stop failed"
	assert_eq "$(cat "$cmds_log")" "" "no commands when unit absent"

	linux_unit "$host_file" >"${sysdir}/${unit}"
	linux_stop "$host_file" "$sysdir" || fail "owned stop failed: ${LK_ERR}"
	assert_eq "$(cat "$cmds_log")" "$(printf 'systemctl show -p DropInPaths --value %s\nsystemctl stop %s\nsystemctl disable %s' "$unit" "$unit" "$unit")" "owned stop commands"

	: >"$cmds_log"
	printf 'foreign unit' >"${sysdir}/${unit}"
	if linux_stop "$host_file" "$sysdir"; then
		fail "foreign edge unit stopped"
	fi
	assert_contains "$LK_ERR" "retiring edge service differs" "foreign unit err"
	assert_eq "$(cat "$cmds_log")" "" "no commands on foreign unit"
	echo "PASS test_service_lifecycle"
}

test_install_activate_retry_and_rollback
test_restrictive_installer_umask_preserves_declared_public_modes
test_readiness_failure_keeps_previous
test_active_failure_restores_previous
test_failed_restoration_retains_nonterminal_journal
test_same_version_different_bytes
test_substituted_copy_never_activates
test_changed_installed_bytes_blocks_activation_and_rollback
test_extra_member_and_mode_change
test_runtime_prerequisites_fail_before_mutation
test_foreign_operation_and_concurrent_lock
test_docs_only_preserves_unselected_service_tree_and_history
test_interruptions_recover_without_false_history
test_changed_runtime_edge_and_manifest_bindings
test_systemd_masks
test_active_edge_startup
test_service_lifecycle
