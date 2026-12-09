#!/usr/bin/env bash
# Shared deterministic test helpers for graph release contract suites.

# shellcheck disable=SC2034
LK_GRAPH_HOST_LIB_ONLY=1
REL_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=./process.sh
source "${REL_DIR}/process.sh"
# shellcheck source=./instances.sh
source "${REL_DIR}/instances.sh"
# shellcheck source=./host.sh
source "${REL_DIR}/host.sh"

TEST_SCRATCH=""
TEST_ROOT=""
TEST_RT_DIR=""

RT_READY=1
RT_PINNED=1
RT_REJECTED_VERSIONS=""
RT_RESTARTS=0
RT_PROC_REJECTED=""
RT_PROC_REJECT_STOP=""
FAULT_POINT=""

fail() {
	echo "FAIL: $*" >&2
	exit 1
}

assert_eq() {
	local actual="$1"
	local expected="$2"
	local msg="${3:-mismatch}"
	if [[ "$actual" != "$expected" ]]; then
		fail "${msg}: expected '${expected}', got '${actual}'"
	fi
}

assert_ne() {
	local actual="$1"
	local unexpected="$2"
	local msg="${3:-values should differ}"
	if [[ "$actual" == "$unexpected" ]]; then
		fail "${msg}: unexpectedly equal to '${unexpected}'"
	fi
}

assert_contains() {
	local haystack="$1"
	local needle="$2"
	local msg="${3:-substring not found}"
	if [[ "$haystack" != *"$needle"* ]]; then
		fail "${msg}: expected '${needle}' in '${haystack}'"
	fi
}

assert_not_contains() {
	local haystack="$1"
	local needle="$2"
	local msg="${3:-unexpected substring}"
	if [[ "$haystack" == *"$needle"* ]]; then
		fail "${msg}: unexpectedly found '${needle}' in '${haystack}'"
	fi
}

# Create a test root under current directory (non-world-writable ancestors, matching Linux host check).
test_setup_root() {
	test_teardown_root
	TEST_SCRATCH="$(mktemp -d "${PWD}/.lk-rel-test-XXXXXX")"
	chmod 700 "$TEST_SCRATCH"
	TEST_ROOT="${TEST_SCRATCH}/root"
	TEST_RT_DIR="${TEST_SCRATCH}/rt"
	mkdir -m 755 "$TEST_ROOT"
	mkdir -m 700 "$TEST_RT_DIR"
	RT_READY=1
	RT_PINNED=1
	RT_REJECTED_VERSIONS=""
	RT_RESTARTS=0
	RT_PROC_REJECTED=""
	RT_PROC_REJECT_STOP=""
	FAULT_POINT=""
	printf '{}\n' >"${TEST_RT_DIR}/running.json"
	printf '[]\n' >"${TEST_RT_DIR}/enabled.json"
	: >"${TEST_RT_DIR}/events.tsv"
}

test_teardown_root() {
	if [[ -n "${TEST_SCRATCH:-}" && -d "$TEST_SCRATCH" ]]; then
		chmod -R u+rwx "$TEST_SCRATCH" 2>/dev/null || true
		rm -rf -- "$TEST_SCRATCH"
	fi
	TEST_SCRATCH=""
	TEST_ROOT=""
	TEST_RT_DIR=""
}

trap test_teardown_root EXIT

# Deterministic mock edge runtime hooks.
use_mock_runtime() {
	runtime_preflight() {
		if [[ "$RT_PINNED" != "1" ]]; then
			lk_fail "runtime/TLS prerequisites changed"
			return 1
		fi
		return 0
	}
	runtime_candidate() {
		if [[ "$RT_READY" != "1" ]]; then
			lk_fail "candidate readiness failed"
			return 1
		fi
		return 0
	}
	runtime_restart() {
		RT_RESTARTS=$((RT_RESTARTS + 1))
		return 0
	}
	runtime_active() {
		local releases_json="$2"
		local rel bname
		while IFS= read -r rel; do
			[[ -n "$rel" ]] || continue
			bname="${rel##*/}"
			if [[ " ${RT_REJECTED_VERSIONS} " == *" ${bname} "* ]]; then
				lk_fail "active route failed"
				return 1
			fi
		done < <(jq -r '.[]' <<<"$releases_json")
		return 0
	}
	runtime_stop() {
		return 0
	}
	machine_fault() {
		if [[ -n "$FAULT_POINT" && "$1" == "$FAULT_POINT" ]]; then
			return 99
		fi
		return 0
	}
}

# Deterministic mock process runtime hooks (matching test_instances.ProcessRuntime).
use_mock_processes() {
	proc_check() {
		return 0
	}
	proc_observe() {
		local release="$1"
		local contract_json="$2"
		local bname="${release##*/}"
		if [[ " ${RT_PROC_REJECTED} " == *" ${bname} "* ]]; then
			lk_fail "application readiness failed"
			return 1
		fi
		local canon
		canon="$(jq -cS '.' <<<"$contract_json")"
		if ! jq -e --arg r "$release" --argjson c "$canon" '(.[$r] // null) == $c' "${TEST_RT_DIR}/running.json" >/dev/null 2>&1; then
			lk_fail "application readiness failed"
			return 1
		fi
		printf 'observe\t%s\n' "$release" >>"${TEST_RT_DIR}/events.tsv"
		PROC_OBSERVATION_JSON='{"kind":"fixture_local_observation","attestation":"absent"}'
		return 0
	}
	proc_start() {
		local release="$1"
		local contract_json="$2"
		local addr
		addr="$(jq -r '.address' <<<"$contract_json")"
		if jq -e --arg r "$release" --arg a "$addr" 'to_entries | any(.key != $r and .value.address == $a)' "${TEST_RT_DIR}/running.json" >/dev/null 2>&1; then
			lk_fail "port occupied"
			return 1
		fi
		local tmp
		tmp="$(mktemp "${TEST_RT_DIR}/.run-XXXXXX")"
		jq -cS --arg r "$release" --argjson c "$contract_json" '. + {($r): $c}' "${TEST_RT_DIR}/running.json" >"$tmp"
		mv -f -- "$tmp" "${TEST_RT_DIR}/running.json"
		printf 'start\t%s\n' "$release" >>"${TEST_RT_DIR}/events.tsv"
		proc_observe "$release" "$contract_json"
	}
	proc_enable() {
		local release="$1"
		local contract_json="$2"
		proc_observe "$release" "$contract_json" || return 1
		local tmp
		tmp="$(mktemp "${TEST_RT_DIR}/.en-XXXXXX")"
		jq -c --arg r "$release" '(. + [$r]) | unique' "${TEST_RT_DIR}/enabled.json" >"$tmp"
		mv -f -- "$tmp" "${TEST_RT_DIR}/enabled.json"
		printf 'enable\t%s\n' "$release" >>"${TEST_RT_DIR}/events.tsv"
		return 0
	}
	proc_stop_if_installed() {
		local release="$1"
		local bname="${release##*/}"
		if [[ " ${RT_PROC_REJECT_STOP} " == *" ${bname} "* ]]; then
			lk_fail "cannot stop process"
			return 1
		fi
		local tmp
		tmp="$(mktemp "${TEST_RT_DIR}/.run-XXXXXX")"
		jq -cS --arg r "$release" 'del(.[$r])' "${TEST_RT_DIR}/running.json" >"$tmp"
		mv -f -- "$tmp" "${TEST_RT_DIR}/running.json"
		tmp="$(mktemp "${TEST_RT_DIR}/.en-XXXXXX")"
		jq -c --arg r "$release" 'map(select(. != $r))' "${TEST_RT_DIR}/enabled.json" >"$tmp"
		mv -f -- "$tmp" "${TEST_RT_DIR}/enabled.json"
		printf 'stop\t%s\n' "$release" >>"${TEST_RT_DIR}/events.tsv"
		return 0
	}
}

make_static_request() {
	local root="$1"
	local version="${2:-v1}"
	local content="${3:-first}"
	local content_sha content_len content_b64 caddy_sha caddy_b64 host_json op
	content_sha="$(lk_sha256_str "$content")"
	content_len="${#content}"
	content_b64="$(printf '%s' "$content" | base64 | tr -d '\r\n')"
	caddy_sha="$(lk_sha256_str "caddy")"
	caddy_b64="$(printf '%s' "caddy" | base64 | tr -d '\r\n')"

	host_json="$(jq -ncS \
		--arg root "$root" \
		--arg sha "$content_sha" \
		--argjson size "$content_len" \
		--arg csha "$caddy_sha" \
		'{
			root: $root,
			units: {"frontends.docs": {"index.html": {kind: "file", mode: 420, size: $size, sha256: $sha}}},
			edge: {test: "generated routes"},
			caddy_sha256: $csha
		}')"
	op="$(lk_sha256_str "$(jq -ncS --arg v "$version" --argjson h "$host_json" '[$v, $h]')")"
	jq -nc \
		--arg op "$op" \
		--arg ver "$version" \
		--argjson host "$host_json" \
		--arg fb64 "$content_b64" \
		--arg cb64 "$caddy_b64" \
		'{
			action: "prepare",
			operation: $op,
			version: $ver,
			host: $host,
			files: {"frontends.docs/index.html": $fb64},
			caddy: $cb64,
			rollback: false
		}'
}

make_exec_request() {
	local root="$1"
	local version="${2:-v1}"
	local body="${3:-binary one}"
	local unit="${4:-services.compiler}"
	local body_sha body_len body_b64 caddy_sha caddy_b64 host_json op
	body_sha="$(lk_sha256_str "$body")"
	body_len="${#body}"
	body_b64="$(printf '%s' "$body" | base64 | tr -d '\r\n')"
	caddy_sha="$(lk_sha256_str "caddy")"
	caddy_b64="$(printf '%s' "caddy" | base64 | tr -d '\r\n')"

	host_json="$(jq -ncS \
		--arg root "$root" \
		--arg unit "$unit" \
		--arg sha "$body_sha" \
		--argjson size "$body_len" \
		--arg csha "$caddy_sha" \
		'{
			root: $root,
			units: {($unit): {}},
			executables: {
				($unit): {
					account: "compiler",
					address: "127.0.0.1:9001",
					address_env: "PLAY_BIND",
					environment: {PLAY_BIND: "127.0.0.1:9001"},
					health: "/healthz",
					ready: "/readyz",
					runtime: null,
					backend: {sha256: $sha, size: $size, mode: 493}
				}
			},
			edge: {routes: [{handler: "reverse_proxy", upstreams: [{dial: "127.0.0.1:9001"}]}]},
			routes: {($unit): {domain: "play-api.example", mount: "/"}},
			caddy_sha256: $csha
		}')"
	op="$(lk_sha256_str "$(jq -ncS --arg v "$version" --argjson h "$host_json" '[$v, $h]')")"
	jq -nc \
		--arg op "$op" \
		--arg ver "$version" \
		--arg unit "$unit" \
		--argjson host "$host_json" \
		--arg bb64 "$body_b64" \
		--arg cb64 "$caddy_b64" \
		'{
			action: "prepare",
			operation: $op,
			version: $ver,
			host: $host,
			files: {},
			backends: {($unit): $bb64},
			caddy: $cb64,
			rollback: false
		}'
}

deploy_request() {
	local req_json="$1"
	machine_run "$req_json" || return $?
	local act_json
	act_json="$(jq -c '.action = "activate"' <<<"$req_json")"
	machine_run "$act_json" || return $?
	return 0
}
