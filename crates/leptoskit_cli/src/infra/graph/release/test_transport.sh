#!/usr/bin/env bash
# Exercise the actual remote command and bounded local process transport.

set -euo pipefail

# shellcheck disable=SC2034
LK_GRAPH_TRANSPORT_LIB_ONLY=1
REL_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=./lib_test.sh
source "${REL_DIR}/lib_test.sh"
# shellcheck source=./transport.sh
source "${REL_DIR}/transport.sh"

# Save original transport_exchange so subtests can restore it cleanly.
REAL_TRANSPORT_EXCHANGE_DEF="$(declare -f transport_exchange)"
restore_transport_exchange() {
	eval "$REAL_TRANSPORT_EXCHANGE_DEF"
}

make_envelope_file() {
	local dir="$1"
	local worker="$2"
	local out_file="$3"
	local identity="${dir}/identity with spaces"
	printf 'test credential placeholder' >"$identity"
	chmod 600 "$identity"
	jq -nc \
		--arg id "$identity" \
		--arg worker "$worker" \
		'{
			host: {trust: {identity: $id, ipv4: "192.0.2.1", port: 2222, host_key: "ssh-ed25519 dGVzdA=="}},
			worker: $worker,
			request: {action: "activate", operation: "test"}
		}' >"$out_file"
}

test_exact_worker_runs_with_request_and_pinned_ssh_options() {
	test_setup_root
	restore_transport_exchange
	# shellcheck disable=SC2016
	local worker=$'r="$(cat)"; op="$(jq -r .operation <<<"$r")"; jq -nc --arg op "$op" "{phase:\\"complete\\",operation:\\$op,quoted:\\"it\x27s exact\\"}"'
	local env_file="${TEST_SCRATCH}/env.json"
	local res_file="${TEST_SCRATCH}/res.json"
	make_envelope_file "$TEST_SCRATCH" "$worker" "$env_file"

	# Intercept transport_exchange to inspect the exact ssh argv & known_hosts,
	# then run the remote command locally via /bin/sh -c without a network host.
	transport_exchange() {
		local req_f="$1"
		local out_f="$2"
		local timeout_s="$3"
		local out_lim="$4"
		shift 4
		[[ "${1:-}" == "--" ]] && shift
		local cmd=("$@")
		assert_eq "${cmd[0]}" "ssh" "cmd[0]"
		assert_eq "${cmd[1]}" "-F" "cmd[1]"
		assert_eq "${cmd[2]}" "/dev/null" "cmd[2]"

		local joined=" ${cmd[*]} "
		local opt
		for opt in "BatchMode=yes" "StrictHostKeyChecking=yes" "IdentityAgent=none" "ForwardAgent=no" "IdentitiesOnly=yes" "GlobalKnownHostsFile=/dev/null"; do
			assert_contains "$joined" " ${opt} " "ssh option ${opt}"
		done

		local known="" arg
		for arg in "${cmd[@]}"; do
			if [[ "$arg" == UserKnownHostsFile=* ]]; then
				known="${arg#UserKnownHostsFile=}"
				break
			fi
		done
		[[ -n "$known" ]] || fail "missing UserKnownHostsFile"
		assert_eq "$(cat "$known")" "$(printf '[192.0.2.1]:2222 ssh-ed25519 dGVzdA==\n192.0.2.1 ssh-ed25519 dGVzdA==')" "known_hosts content"

		local n=${#cmd[@]}
		assert_eq "${cmd[$((n - 5))]}" "-p" "port flag"
		assert_eq "${cmd[$((n - 4))]}" "2222" "port val"
		assert_eq "${cmd[$((n - 3))]}" "--" "end of opts"
		assert_eq "${cmd[$((n - 2))]}" "root@192.0.2.1" "target"

		local remote_cmd="${cmd[$((n - 1))]}"
		restore_transport_exchange
		transport_exchange "$req_f" "$out_f" "$timeout_s" "$out_lim" -- /bin/sh -c "$remote_cmd"
	}

	transport_run_envelope "$env_file" "$res_file" || fail "transport_run_envelope failed: ${TRANSPORT_ERR}"
	assert_eq "$(jq -r '.quoted' "$res_file")" "it's exact" "quoted payload roundtrip"
	restore_transport_exchange
	echo "PASS test_exact_worker_runs_with_request_and_pinned_ssh_options"
}

test_incomplete_wrong_operation_and_error_never_report_success() {
	test_setup_root
	local env_file="${TEST_SCRATCH}/env.json"
	local res_file="${TEST_SCRATCH}/res.json"
	make_envelope_file "$TEST_SCRATCH" "" "$env_file"

	local val
	for val in \
		'{"phase":"reverted","operation":"test"}' \
		'{"phase":"complete","operation":"other"}' \
		'{"error":"failed"}' \
		'[]'; do
		MOCK_REPLY="$val"
		transport_exchange() {
			printf '%s\n' "$MOCK_REPLY" >"$2"
			return 0
		}
		if transport_run_envelope "$env_file" "$res_file"; then
			restore_transport_exchange
			fail "bad remote reply accepted: ${val}"
		fi
	done
	restore_transport_exchange
	echo "PASS test_incomplete_wrong_operation_and_error_never_report_success"
}

test_private_identity_required_before_starting_ssh() {
	test_setup_root
	local env_file="${TEST_SCRATCH}/env.json"
	local res_file="${TEST_SCRATCH}/res.json"
	make_envelope_file "$TEST_SCRATCH" "" "$env_file"
	chmod 644 "${TEST_SCRATCH}/identity with spaces"

	local called=0
	transport_exchange() {
		called=1
		return 0
	}
	if transport_run_envelope "$env_file" "$res_file"; then
		restore_transport_exchange
		fail "world-readable identity accepted"
	fi
	restore_transport_exchange
	assert_eq "$called" "0" "ssh was invoked despite bad identity permissions"
	echo "PASS test_private_identity_required_before_starting_ssh"
}

test_upload_and_reply_can_exceed_pipe_capacity() {
	test_setup_root
	restore_transport_exchange
	local req_file="${TEST_SCRATCH}/big.in"
	local out_file="${TEST_SCRATCH}/big.out"
	perl -e 'print "x" x (256 * 1024)' >"$req_file"

	# shellcheck disable=SC2016
	transport_exchange "$req_file" "$out_file" 10 1048576 -- \
		perl -e '$| = 1; print "y" x 131072; local $/; my $d = <STDIN>; print $d;' ||
		fail "large upload/reply failed: ${TRANSPORT_ERR}"

	local expected_file="${TEST_SCRATCH}/big.exp"
	perl -e 'print "y" x 131072; print "x" x (256 * 1024)' >"$expected_file"
	cmp -s "$out_file" "$expected_file" || fail "large upload/reply bytes mismatch"
	echo "PASS test_upload_and_reply_can_exceed_pipe_capacity"
}

test_output_limit_applies_while_child_is_running() {
	test_setup_root
	restore_transport_exchange
	local req_file="${TEST_SCRATCH}/empty.in"
	local out_file="${TEST_SCRATCH}/flood.out"
	: >"$req_file"

	# shellcheck disable=SC2016
	if transport_exchange "$req_file" "$out_file" 5 1024 -- \
		perl -e 'my $buf = "x" x 65536; while (1) { syswrite(STDOUT, $buf) or exit 0; }'; then
		fail "unbounded output succeeded"
	fi
	assert_contains "$TRANSPORT_ERR" "output exceeds" "output limit error"
	echo "PASS test_output_limit_applies_while_child_is_running"
}

test_timeout_and_nonzero_exit_fail() {
	test_setup_root
	restore_transport_exchange
	local req_file="${TEST_SCRATCH}/empty.in"
	local out_file="${TEST_SCRATCH}/t.out"
	: >"$req_file"

	if transport_exchange "$req_file" "$out_file" 0.05 1048576 -- sleep 5; then
		fail "timed-out child succeeded"
	fi
	assert_contains "$TRANSPORT_ERR" "deadline exceeded" "timeout error"

	if transport_exchange "$req_file" "$out_file" 5 1048576 -- bash -c 'exit 7'; then
		fail "nonzero child succeeded"
	fi
	assert_contains "$TRANSPORT_ERR" "SSH failed" "nonzero error"
	echo "PASS test_timeout_and_nonzero_exit_fail"
}

test_two_large_asset_releases_fit_the_actual_transport_bound() {
	test_setup_root
	restore_transport_exchange

	local worker_script="${TEST_SCRATCH}/large-worker.sh"
	cat >"$worker_script" <<EOF
#!/usr/bin/env bash
set -euo pipefail
export LK_GRAPH_HOST_LIB_ONLY=1
source "${REL_DIR}/lib_test.sh"
use_mock_runtime
tmp_in="\$(mktemp "\${TMPDIR:-/tmp}/lk-lw-XXXXXX")"
trap 'rm -f -- "\$tmp_in"' EXIT
cat >"\$tmp_in"
if machine_run_file "\$tmp_in"; then
	printf '%s\n' "\$HOST_RESULT_JSON"
else
	printf '{"error":"%s"}\n' "\$LK_ERR" >&2
	exit 1
fi
EOF
	chmod 700 "$worker_script"

	make_large_release_file() {
		local version="$1"
		local content="$2"
		local out_file="$3"
		local content_sha content_b64 x_sha caddy_sha caddy_b64
		content_sha="$(lk_sha256_str "$content")"
		content_b64="$(printf '%s' "$content" | base64 | tr -d '\r\n')"
		x_sha="$(lk_sha256_str "x")"
		caddy_sha="$(lk_sha256_str "caddy")"
		caddy_b64="$(printf '%s' "caddy" | base64 | tr -d '\r\n')"

		jq -ncS \
			--arg root "$TEST_ROOT" \
			--arg ver "$version" \
			--arg csha "$content_sha" \
			--argjson clen "${#content}" \
			--arg cb64 "$content_b64" \
			--arg xsha "$x_sha" \
			--arg cadsha "$caddy_sha" \
			--arg cadb64 "$caddy_b64" \
			'
			def pad5: tostring | ("00000" + .) | .[-5:];
			(
				{ "index.html": {kind: "file", mode: 420, size: $clen, sha256: $csha} }
				+ ([range(10000) | {key: ("page-" + pad5 + ".txt"), value: {kind: "file", mode: 420, size: 1, sha256: $xsha}}] | from_entries)
			) as $tree
			| (
				{ "frontends.docs/index.html": $cb64 }
				+ ([range(10000) | {key: ("frontends.docs/page-" + pad5 + ".txt"), value: "eA=="}] | from_entries)
			) as $files
			| {
				root: $root,
				units: {"frontends.docs": $tree},
				edge: {test: "generated routes"},
				caddy_sha256: $cadsha
			} as $host
			| {
				action: "prepare",
				operation: "PLACEHOLDER",
				version: $ver,
				host: $host,
				files: $files,
				caddy: $cadb64,
				rollback: false
			}
			' >"$out_file"

		local op_hash
		op_hash="$(jq -cS '[.version, .host]' "$out_file" | tr -d '\n' | (sha256sum 2>/dev/null || shasum -a 256) | awk '{print $1}')"
		jq -c --arg op "$op_hash" '.operation = $op' "$out_file" >"${out_file}.tmp"
		mv -f -- "${out_file}.tmp" "$out_file"
	}

	exchange_large() {
		local req_f="$1"
		local out_f="${TEST_SCRATCH}/large.out"
		transport_exchange "$req_f" "$out_f" 180 1048576 -- bash "$worker_script" || fail "large exchange failed: ${TRANSPORT_ERR}"
		local sz
		sz="$(wc -c <"$out_f" | tr -d '[:space:]')"
		((sz < 65536)) || fail "reply exceeded 64 KiB (${sz} bytes)"
		cat "$out_f"
	}

	local pair ver content req_f act_f stat_f out op i
	for pair in "v1|first" "v2|second"; do
		ver="${pair%%|*}"
		content="${pair#*|}"
		req_f="${TEST_SCRATCH}/req-${ver}.json"
		act_f="${TEST_SCRATCH}/act-${ver}.json"
		stat_f="${TEST_SCRATCH}/stat-${ver}.json"
		make_large_release_file "$ver" "$content" "$req_f"
		op="$(jq -r '.operation' "$req_f")"

		for i in 1 2; do
			out="$(exchange_large "$req_f")"
			assert_eq "$(jq -r '.operation' <<<"$out")" "$op" "${ver} prepare ${i} op"
			assert_eq "$(jq -r '.phase' <<<"$out")" "prepared" "${ver} prepare ${i} phase"
		done

		jq -c '.action = "activate"' "$req_f" >"$act_f"
		for i in 1 2; do
			out="$(exchange_large "$act_f")"
			assert_eq "$(jq -r '.phase' <<<"$out")" "complete" "${ver} activate ${i} phase"
		done

		jq -c '.action = "status"' "$req_f" >"$stat_f"
		out="$(exchange_large "$stat_f")"
		assert_eq "$(jq -r '.journal.version' <<<"$out")" "$ver" "${ver} status version"
		assert_eq "$(jq -r '.current["frontends.docs"]' <<<"$out")" "releases/${ver}" "${ver} status pointer"
	done

	local j_size prev_pin_count
	j_size="$(wc -c <"${TEST_ROOT}/journal.json" | tr -d '[:space:]')"
	((j_size > 1048576)) || fail "expected journal > 1 MiB, got ${j_size}"
	prev_pin_count="$(jq -r '.previous_pins["frontends.docs"] | length' "${TEST_ROOT}/journal.json")"
	assert_eq "$prev_pin_count" "10001" "previous_pins file count"
	echo "PASS test_two_large_asset_releases_fit_the_actual_transport_bound"
}

test_exact_worker_runs_with_request_and_pinned_ssh_options
test_incomplete_wrong_operation_and_error_never_report_success
test_private_identity_required_before_starting_ssh
test_upload_and_reply_can_exceed_pipe_capacity
test_output_limit_applies_while_child_is_running
test_timeout_and_nonzero_exit_fail
test_two_large_asset_releases_fit_the_actual_transport_bound
