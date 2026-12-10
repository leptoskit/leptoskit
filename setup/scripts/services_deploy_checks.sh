#!/usr/bin/env bash
# Check a deployed copy of examples/analytics through its edge.
#
# The deployment runs the analytics app, its analytics service, and the echo
# service from setup/services_echo, and `--base` is the one address the
# outside reaches it at: the Compose edge, or the Kubernetes Ingress. Every
# check goes through that address only, the way a browser would.
#
# Target-specific checks (unpublished service ports, Postgres roles) are in
# the shell scripts that start each deployment.

set -euo pipefail

ANALYTICS="/_leptoskit/services/analytics"
ECHO="/_leptoskit/services/echo"
# What the echo service answers on any path it doesn't serve.
ECHO_FALLBACK="echo-fallback"

SDC_WORKDIR=""
SDC_PASSED=0
SDC_STATUS=""
SDC_HEADERS=""
SDC_BODY_FILE=""
SDC_BODY=""
SDC_ERROR=""

sdc_cleanup() {
	if [[ -n "$SDC_WORKDIR" && -d "$SDC_WORKDIR" ]]; then
		rm -rf -- "$SDC_WORKDIR"
		SDC_WORKDIR=""
	fi
}

sdc_ensure_workdir() {
	if [[ -z "$SDC_WORKDIR" || ! -d "$SDC_WORKDIR" ]]; then
		SDC_WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-sdc-XXXXXX")"
	fi
}

sdc_now() {
	printf '%s\n' "$SECONDS"
}

sdc_sleep() {
	sleep "$1"
}

sdc_request() {
	local base="$1"
	local path="$2"
	local method="${3:-GET}"
	local body="${4-}"
	local extra_header="${5-}"

	sdc_ensure_workdir
	local headers_file="$SDC_WORKDIR/headers.txt"
	local body_file="$SDC_WORKDIR/body.bin"
	local err_file="$SDC_WORKDIR/err.txt"
	local body_in="$SDC_WORKDIR/req.json"
	rm -f "$headers_file" "$body_file" "$err_file" "$body_in"

	local args=(
		--silent
		--show-error
		--connect-timeout 20
		--max-time 20
		--dump-header "$headers_file"
		--output "$body_file"
		--write-out '%{http_code}'
		-X "$method"
	)
	if [[ -n "$body" ]]; then
		printf '%s' "$body" >"$body_in"
		args+=(-H "Content-Type: application/json" --data-binary "@$body_in")
	fi
	if [[ -n "$extra_header" ]]; then
		args+=(-H "$extra_header")
	fi
	args+=("${base}${path}")

	SDC_STATUS=""
	SDC_HEADERS=""
	SDC_BODY_FILE="$body_file"
	SDC_BODY=""
	SDC_ERROR=""

	local code rc=0
	code="$(curl "${args[@]}" 2>"$err_file")" || rc=$?
	if [[ "$rc" -ne 0 ]]; then
		SDC_ERROR="$(cat "$err_file" 2>/dev/null || echo "curl exited $rc")"
		return 1
	fi

	SDC_STATUS="$code"
	SDC_HEADERS="$(tr -d '\r' <"$headers_file")"
	SDC_BODY="$(cat "$body_file")"
	return 0
}

sdc_check() {
	local name="$1"
	local ok="$2"
	local detail="${3-}"
	if [[ "$ok" != "1" ]]; then
		if [[ -n "$detail" ]]; then
			echo "FAIL ${name}: ${detail}" >&2
		else
			echo "FAIL ${name}" >&2
		fi
		exit 1
	fi
	printf 'PASS %s\n' "$name"
	SDC_PASSED=$((SDC_PASSED + 1))
}

rendered_total() {
	local body_file="$1"
	awk '
		{
			if (NR > 1) s = s "\n" $0
			else s = $0
		}
		END {
			if (match(s, /Events: ((<!--[^>]*-->)|<!>|[[:space:]])*<strong>((<!--[^>]*-->)|<!>|[[:space:]])*[0-9]+/)) {
				m = substr(s, RSTART, RLENGTH)
				if (match(m, /[0-9]+$/)) {
					print substr(m, RSTART, RLENGTH)
					exit 0
				}
			}
			exit 1
		}
	' "$body_file"
}

request_eventually() {
	local base="$1"
	local path="$2"
	local method="${3:-GET}"
	local body="${4-}"
	local extra_header="${5-}"
	local seconds="${6:-90}"

	local now deadline
	now="$(sdc_now)"
	deadline=$((now + seconds))
	while true; do
		local ok=1
		if ! sdc_request "$base" "$path" "$method" "$body" "$extra_header"; then
			ok=0
			SDC_STATUS=""
		fi
		now="$(sdc_now)"
		if [[ "$ok" -eq 1 && "$SDC_STATUS" != "502" && "$SDC_STATUS" != "503" ]] || [[ "$now" -gt "$deadline" ]]; then
			if [[ "$ok" -eq 0 || -z "$SDC_STATUS" ]]; then
				echo "FAIL ${method} ${path} never connected" >&2
				exit 1
			fi
			return 0
		fi
		sdc_sleep 2
	done
}

summary_total() {
	local base="$1"
	request_eventually "$base" "${ANALYTICS}/api/summary" "POST" '{"days":7}'
	if [[ "$SDC_STATUS" != "200" ]]; then
		echo "FAIL summary answered ${SDC_STATUS}: ${SDC_BODY}" >&2
		exit 1
	fi
	jq -er '.total' "$SDC_BODY_FILE"
}

upgrade() {
	local base="$1"
	local path="$2"
	local origin="$3"

	local rest netloc host port
	rest="${base#*://}"
	netloc="${rest%%/*}"
	if [[ "$netloc" == *:* ]]; then
		host="${netloc%:*}"
		port="${netloc##*:}"
	else
		host="$netloc"
		port="80"
	fi

	local key
	key="$(openssl rand -base64 16)"

	exec 3<>"/dev/tcp/${host}/${port}"
	printf 'GET %s HTTP/1.1\r\nHost: %s\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: %s\r\nOrigin: %s\r\n\r\n' \
		"$path" "$netloc" "$key" "$origin" >&3

	local status_line=""
	IFS= read -r -t 20 status_line <&3 || true
	exec 3>&-
	exec 3<&-

	status_line="${status_line%$'\r'}"
	local _proto code _rest
	IFS=' ' read -r _proto code _rest <<<"$status_line"
	if [[ "$code" =~ ^[0-9]+$ ]]; then
		printf '%s\n' "$code"
	fi
}

wait_until_ready() {
	local base="$1"
	local deadline="$2"

	while true; do
		local pending=""
		local probe_path probe_method probe_body
		local probes=(
			"/readyz|GET|"
			"${ANALYTICS}/api/summary|POST|{\"days\":7}"
			"${ECHO}/headers|GET|"
		)
		local spec
		for spec in "${probes[@]}"; do
			IFS='|' read -r probe_path probe_method probe_body <<<"$spec"
			if sdc_request "$base" "$probe_path" "$probe_method" "$probe_body"; then
				if [[ "$SDC_STATUS" != "200" ]]; then
					pending="${pending:+${pending}, }${probe_path} answered ${SDC_STATUS}"
				fi
			else
				pending="${pending:+${pending}, }${probe_path}: ${SDC_ERROR}"
			fi
		done
		if [[ -z "$pending" ]]; then
			return 0
		fi
		if [[ "$(sdc_now)" -gt "$deadline" ]]; then
			echo "FAIL ${base} routes never became ready: ${pending}" >&2
			exit 1
		fi
		sdc_sleep 2
	done
}

tail_body() {
	tail -c 2000 "$SDC_BODY_FILE" 2>/dev/null || true
}

set_cookie_headers() {
	printf '%s\n' "$SDC_HEADERS" | grep -i '^set-cookie:' || true
}

usage() {
	echo "usage: services_deploy_checks.sh --base <url> --origin <origin> --echo-trust <isolated|first-party>" >&2
	exit 2
}

main() {
	trap sdc_cleanup EXIT
	local base=""
	local origin=""
	local echo_trust=""

	while [[ $# -gt 0 ]]; do
		case "$1" in
		--base)
			[[ $# -ge 2 ]] || usage
			base="$2"
			shift 2
			;;
		--base=*)
			base="${1#--base=}"
			shift
			;;
		--origin)
			[[ $# -ge 2 ]] || usage
			origin="$2"
			shift 2
			;;
		--origin=*)
			origin="${1#--origin=}"
			shift
			;;
		--echo-trust)
			[[ $# -ge 2 ]] || usage
			echo_trust="$2"
			shift 2
			;;
		--echo-trust=*)
			echo_trust="${1#--echo-trust=}"
			shift
			;;
		*)
			usage
			;;
		esac
	done

	[[ -n "$base" && -n "$origin" ]] || usage
	if [[ "$echo_trust" != "isolated" && "$echo_trust" != "first-party" ]]; then
		usage
	fi

	base="${base%/}"
	local now
	now="$(sdc_now)"
	wait_until_ready "$base" "$((now + 120))"

	local probe ok
	for probe in "/healthz" "/readyz"; do
		sdc_request "$base" "$probe"
		[[ "$SDC_STATUS" == "200" ]] && ok=1 || ok=0
		sdc_check "the app's ${probe} answers 200 through the edge" "$ok" "$SDC_STATUS"
	done

	sdc_request "$base" "/"
	if [[ "$SDC_STATUS" == "200" ]] && grep -qF "Events, counted somewhere else." "$SDC_BODY_FILE"; then
		ok=1
	else
		ok=0
	fi
	sdc_check "the page renders" "$ok" "$SDC_STATUS"

	if grep -qF 'class="problem"' "$SDC_BODY_FILE"; then
		ok=0
	else
		ok=1
	fi
	sdc_check "the page has no service error" "$ok" "$(tail_body)"

	local before=""
	if before="$(rendered_total "$SDC_BODY_FILE")"; then
		ok=1
	else
		ok=0
	fi
	sdc_check "the server rendered the service's count" "$ok" "$(tail_body)"

	local live_total
	live_total="$(summary_total "$base")"
	[[ "$before" == "$live_total" ]] && ok=1 || ok=0
	sdc_check "the rendered count matches the service's summary" "$ok" "rendered ${before}"

	sdc_request \
		"$base" \
		"${ANALYTICS}/api/capture" \
		"POST" \
		'{"event":"clicked_buy","distinct_id":"deploy-check","properties":{"page":"/"}}'
	[[ "$SDC_STATUS" == "200" ]] && ok=1 || ok=0
	sdc_check "a capture through the public prefix succeeds" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	sdc_request "$base" "/"
	local after="" expected_after=$((before + 1))
	after="$(rendered_total "$SDC_BODY_FILE" || true)"
	[[ "$after" == "$expected_after" ]] && ok=1 || ok=0
	sdc_check "the next render counts the capture" "$ok" "before ${before}, after ${after}"

	live_total="$(summary_total "$base")"
	[[ "$live_total" == "$expected_after" ]] && ok=1 || ok=0
	sdc_check "the service's summary counts it" "$ok"

	sdc_request "$base" "${ANALYTICS}/api/recent" "POST" '{"limit":10}'
	[[ "$SDC_STATUS" == "401" || "$SDC_STATUS" == "403" ]] && ok=1 || ok=0
	sdc_check "an app-only operation refuses a caller without the token" "$ok" "$SDC_STATUS"

	sdc_request "$base" "${ANALYTICS}/api/recent" "POST" '{"limit":10}' "Authorization: Bearer not-the-token"
	[[ "$SDC_STATUS" == "401" || "$SDC_STATUS" == "403" ]] && ok=1 || ok=0
	sdc_check "an app-only operation refuses a wrong token" "$ok" "$SDC_STATUS"

	local ws_status
	ws_status="$(upgrade "$base" "${ANALYTICS}/live" "$origin")"
	[[ "$ws_status" == "101" ]] && ok=1 || ok=0
	sdc_check "the service's live socket upgrades (101) through the edge" "$ok" "$ws_status"

	ws_status="$(upgrade "$base" "${ANALYTICS}/live" "https://elsewhere.example")"
	[[ "$ws_status" == "403" ]] && ok=1 || ok=0
	sdc_check "the live socket refuses a foreign origin" "$ok" "$ws_status"

	request_eventually "$base" "${ECHO}/no-such-path"
	grep -qF "$ECHO_FALLBACK" "$SDC_BODY_FILE" && ok=1 || ok=0
	sdc_check "a path under the echo prefix reaches the echo service" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	local app_path
	for app_path in "/headers" "/_leptoskit/services/echox/headers" "/_leptoskit/services/echo-headers" "/_leptoskit/services"; do
		sdc_request "$base" "$app_path"
		if ! grep -qF "$ECHO_FALLBACK" "$SDC_BODY_FILE" && ! grep -qF "cookie:" "$SDC_BODY_FILE"; then
			ok=1
		else
			ok=0
		fi
		sdc_check "${app_path} goes to the app, not the echo service" "$ok" "${SDC_STATUS} ${SDC_BODY}"
	done

	sdc_request "$base" "/_leptoskit/services/analyticsx/api/summary" "POST" '{"days":7}'
	! grep -qF '"total"' "$SDC_BODY_FILE" && ok=1 || ok=0
	sdc_check "a near miss of the analytics prefix isn't the service's" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	sdc_request "$base" "${ECHO}/headers" "GET" "" "Cookie: session=the-apps-session"
	[[ "$SDC_STATUS" == "200" ]] && ok=1 || ok=0
	sdc_check "the echo service answers through its prefix" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	local set_cookies expected_cookie_file="$SDC_WORKDIR/expected-cookie.txt"
	set_cookies="$(set_cookie_headers)"
	if [[ "$echo_trust" == "isolated" ]]; then
		printf 'cookie: -\n' >"$expected_cookie_file"
		cmp -s "$SDC_BODY_FILE" "$expected_cookie_file" && ok=1 || ok=0
		sdc_check "the edge strips Cookie from an isolated service's requests" "$ok" "$SDC_BODY"
		[[ -z "$set_cookies" ]] && ok=1 || ok=0
		sdc_check "the edge strips Set-Cookie from an isolated service's answers" "$ok" "$set_cookies"
	else
		printf 'cookie: session=the-apps-session\n' >"$expected_cookie_file"
		cmp -s "$SDC_BODY_FILE" "$expected_cookie_file" && ok=1 || ok=0
		sdc_check "a first-party service receives the app's cookies" "$ok" "$SDC_BODY"
		[[ -n "$set_cookies" ]] && ok=1 || ok=0
		sdc_check "a first-party service may set cookies" "$ok" "$SDC_HEADERS"
	fi

	sdc_request "$base" "${ECHO}/volume"
	[[ "$SDC_STATUS" == "200" ]] && ok=1 || ok=0
	sdc_check "the echo service writes to its volume" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	sdc_request "$base" "${ECHO}/app"
	[[ "$SDC_STATUS" == "200" ]] && ok=1 || ok=0
	sdc_check "a service reaches the app at LEPTOSKIT_APP_URL" "$ok" "${SDC_STATUS} ${SDC_BODY}"

	jq -nc --argjson passed "$SDC_PASSED" '{passed: $passed}'
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
	main "$@"
fi
