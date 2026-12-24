#!/usr/bin/env bash
# Exercise a packaged broker's HTTP surface, restart, backup and restore.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=hosted_pilot_smoke.sh
source "$SCRIPT_DIR/hosted_pilot_smoke.sh"

TMP_DIR=""
BROKER_PID=""

cleanup() {
	if [[ -n "$BROKER_PID" ]] && kill -0 "$BROKER_PID" 2>/dev/null; then
		kill -KILL "$BROKER_PID" 2>/dev/null || true
		wait "$BROKER_PID" 2>/dev/null || true
	fi

	if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
		rm -rf -- "$TMP_DIR"
	fi
}
trap cleanup EXIT

run_with_timeout() {
	local seconds="$1"
	shift

	if command -v timeout >/dev/null 2>&1; then
		timeout "$seconds" "$@"
	else
		"$@"
	fi
}

resolve_path() {
	local input="$1"
	if [[ -d "$input" ]]; then
		(cd -- "$input" && pwd -P)
	else
		printf '%s/%s\n' "$(cd -- "$(dirname -- "$input")" && pwd -P)" "$(basename -- "$input")"
	fi
}

pick_loopback_port() {
	local port rc

	for _ in $(seq 1 64); do
		port=$((32768 + (RANDOM % 28232)))
		rc=0
		curl --silent --connect-timeout 1 --max-time 1 "http://127.0.0.1:${port}/" >/dev/null 2>&1 || rc=$?

		if [[ "$rc" -eq 7 ]]; then
			printf '%s\n' "$port"

			return 0
		fi
	done
	echo "could not find an available loopback port" >&2

	return 1
}

start_broker() {
	local binary="$1"
	local site="$2"
	local data="$3"
	local workdir="$4"

	local port origin
	port="$(pick_loopback_port)"
	origin="http://127.0.0.1:${port}"

	"$binary" \
		--data "$data" \
		--url "$origin" \
		serve \
		--assets "$site" \
		--bind "127.0.0.1:${port}" >/dev/null 2>&1 &
	BROKER_PID=$!

	local waited=0

	while [[ "$waited" -lt 300 ]]; do
		if ! kill -0 "$BROKER_PID" 2>/dev/null; then
			local code=0
			wait "$BROKER_PID" || code=$?
			BROKER_PID=""
			echo "broker exited during startup: ${code}" >&2

			return 1
		fi

		if hosted_pilot_request "$workdir" "$origin" "/healthz" "GET" 2>/dev/null &&
			[[ "$HOSTED_PILOT_LAST_STATUS" == "200" ]]; then
			BROKER_ORIGIN="$origin"

			return 0
		fi
		sleep 0.1
		waited=$((waited + 1))
	done

	echo "broker did not become healthy" >&2

	return 1
}

stop_broker() {
	if [[ -z "$BROKER_PID" ]]; then
		return 0
	fi
	local pid="$BROKER_PID"
	if kill -0 "$pid" 2>/dev/null; then
		kill -TERM "$pid" 2>/dev/null || true
	fi
	local waited=0

	while kill -0 "$pid" 2>/dev/null; do
		if [[ "$waited" -ge 300 ]]; then
			kill -KILL "$pid" 2>/dev/null || true
			wait "$pid" 2>/dev/null || true
			BROKER_PID=""
			echo "broker did not drain within 30 seconds" >&2

			return 1
		fi
		sleep 0.1
		waited=$((waited + 1))
	done
	local code=0
	wait "$pid" || code=$?
	BROKER_PID=""
	if [[ "$code" -ne 0 ]]; then
		echo "broker did not shut down cleanly: ${code}" >&2

		return 1
	fi
}

run_operator() {
	local binary="$1"
	local data="$2"
	shift 2
	local subcmd="$1"
	local out rc=0
	out="$(run_with_timeout 30 "$binary" --data "$data" "$@" 2>/dev/null)" || rc=$?

	if [[ "$rc" -ne 0 ]]; then
		echo "operator command ${subcmd} failed: ${rc}" >&2

		return 1
	fi
	printf '%s' "$out" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//'
}

usage() {
	echo "usage: hosted_pilot_local.sh --binary <path> --site <path>" >&2
	exit 2
}

main() {
	local binary_arg=""
	local site_arg=""
	while [[ $# -gt 0 ]]; do
		case "$1" in
		--binary)
			[[ $# -ge 2 ]] || usage
			binary_arg="$2"
			shift 2
			;;
		--binary=*)
			binary_arg="${1#--binary=}"
			shift
			;;
		--site)
			[[ $# -ge 2 ]] || usage
			site_arg="$2"
			shift 2
			;;
		--site=*)
			site_arg="${1#--site=}"
			shift
			;;
		*)
			usage
			;;
		esac
	done

	[[ -n "$binary_arg" && -n "$site_arg" ]] || usage

	local binary site
	binary="$(resolve_path "$binary_arg")"
	site="$(resolve_path "$site_arg")"

	# Override inherited keys: this local drill must not contact a real provider.
	export LEPTOSKIT_HOSTED_KEY="test-only-pilot-drill-key-0123456789"
	export STRIPE_SECRET_KEY="test-only-unused-provider-key"
	export STRIPE_WEBHOOK_SECRET="test-only-unused-webhook-key"
	export STRIPE_CONTROL_PRICE="price_pilot_control"
	export STRIPE_TEAM_PRICE="price_pilot_team"

	TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-pilot-XXXXXX")"
	local data="$TMP_DIR/data"
	local reqdir="$TMP_DIR/req"
	mkdir -p "$reqdir"

	local key
	key="$(run_operator "$binary" "$data" account --id pilot --customer cus_pilot_drill)"

	local report
	start_broker "$binary" "$site" "$data" "$reqdir"
	report="$(hosted_pilot_probe "$BROKER_ORIGIN")"
	hosted_pilot_request "$reqdir" "$BROKER_ORIGIN" "/api/v1/account" "GET" "" "$key"
	if [[ "$HOSTED_PILOT_LAST_STATUS" != "200" ]] ||
		! jq -e '.status == "inactive"' "$HOSTED_PILOT_LAST_BODY" >/dev/null; then
		echo "enrolled account did not start inactive" >&2
		exit 1
	fi
	hosted_pilot_request \
		"$reqdir" \
		"$BROKER_ORIGIN" \
		"/api/v1/installations" \
		"POST" \
		'{"project":"pilot","environment":"acceptance","ownership":"customer"}' \
		"$key"
	if [[ "$HOSTED_PILOT_LAST_STATUS" != "403" ]]; then
		echo "inactive account was permitted to create an installation" >&2
		exit 1
	fi
	stop_broker

	start_broker "$binary" "$site" "$data" "$reqdir"
	hosted_pilot_request "$reqdir" "$BROKER_ORIGIN" "/api/v1/account" "GET" "" "$key"
	if [[ "$HOSTED_PILOT_LAST_STATUS" != "200" ]]; then
		echo "account did not survive a broker restart" >&2
		exit 1
	fi
	stop_broker

	local backup="$TMP_DIR/backup"
	local restored="$TMP_DIR/restored"
	run_operator "$binary" "$data" backup --out "$backup" >/dev/null
	run_operator "$binary" "$restored" restore --from "$backup" >/dev/null

	start_broker "$binary" "$site" "$restored" "$reqdir"
	hosted_pilot_request "$reqdir" "$BROKER_ORIGIN" "/api/v1/account" "GET" "" "$key"
	if [[ "$HOSTED_PILOT_LAST_STATUS" != "401" ]]; then
		echo "restore did not revoke the old account key" >&2
		exit 1
	fi
	stop_broker

	printf '%s\n' "$report" | jq '. + {
		local_recovery: "restart, offline backup, restore and key revocation passed",
		graceful_shutdown: "passed"
	}'
}

main "$@"
