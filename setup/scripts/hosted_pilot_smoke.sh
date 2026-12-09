#!/usr/bin/env bash
# Probe our pilot's public routes without credentials or payment mutations.

set -euo pipefail

HOSTED_PILOT_MAX_BYTES=$((2 * 1024 * 1024))
HOSTED_PILOT_LAST_STATUS=""
HOSTED_PILOT_LAST_HEADERS=""
HOSTED_PILOT_LAST_BODY=""

hosted_pilot_header() {
	local headers_file="$1"
	local wanted="$2"
	awk -v wanted="$wanted" '
		BEGIN { w = tolower(wanted) }
		{
			sub(/\r$/, "")
			idx = index($0, ":")
			if (idx > 0) {
				k = tolower(substr($0, 1, idx - 1))
				if (k == w) {
					v = substr($0, idx + 1)
					sub(/^[[:space:]]+/, "", v)
					sub(/[[:space:]]+$/, "", v)
					val = v
				}
			}
		}
		END { printf "%s", val }
	' "$headers_file"
}

hosted_pilot_request() {
	local workdir="$1"
	local origin="$2"
	local path="$3"
	local method="${4:-GET}"
	local body="${5-}"
	local key="${6-}"

	local headers_file="$workdir/headers.txt"
	local body_file="$workdir/body.bin"
	local status_file="$workdir/status.txt"
	local cfg_file="$workdir/curl.cfg"
	local body_in="$workdir/request.bin"
	rm -f "$headers_file" "$body_file" "$status_file" "$cfg_file" "$body_in"

	{
		printf 'silent\n'
		printf 'show-error\n'
		printf 'connect-timeout = 20\n'
		printf 'max-time = 20\n'
		printf 'dump-header = %s\n' "$(jq -Rn --arg v "$headers_file" '$v')"
		printf 'write-out = "%%{http_code}"\n'
		printf 'url = %s\n' "$(jq -Rn --arg v "${origin}${path}" '$v')"
		if [[ "$method" == "HEAD" ]]; then
			printf 'head\n'
		elif [[ "$method" != "GET" ]]; then
			printf 'request = %s\n' "$(jq -Rn --arg v "$method" '$v')"
		fi
		if [[ -n "$body" ]]; then
			printf '%s' "$body" >"$body_in"
			printf 'header = "Content-Type: application/json"\n'
			printf 'data-binary = %s\n' "$(jq -Rn --arg v "@$body_in" '$v')"
		fi
		if [[ -n "$key" ]]; then
			printf 'header = %s\n' "$(jq -Rn --arg v "Authorization: Bearer $key" '$v')"
		fi
	} >"$cfg_file"
	chmod 600 "$cfg_file"

	local status_code=""
	if [[ "$method" == "HEAD" ]]; then
		status_code="$(curl --config "$cfg_file" --output /dev/null)" || return 1
		: >"$body_file"
	else
		local rc=0
		curl --config "$cfg_file" --output "$body_file" >"$status_file" || rc=$?
		if [[ "$rc" -ne 0 ]]; then
			return "$rc"
		fi
		status_code="$(cat "$status_file")"
	fi

	local size
	size="$(wc -c <"$body_file" | tr -d '[:space:]')"
	if [[ "$size" -gt "$HOSTED_PILOT_MAX_BYTES" ]]; then
		echo "${path}: response exceeded smoke-test limit" >&2
		return 1
	fi

	HOSTED_PILOT_LAST_STATUS="$status_code"
	HOSTED_PILOT_LAST_HEADERS="$headers_file"
	HOSTED_PILOT_LAST_BODY="$body_file"
}

hosted_pilot_validate_origin() {
	local origin="$1"
	local lower_scheme host rest

	if [[ "$origin" == *[[:space:]]* || "$origin" == *"@"* || "$origin" == *"?"* || "$origin" == *"#"* ]]; then
		echo "use an origin without credentials, path, query or fragment" >&2
		return 1
	fi

	case "$origin" in
	http://* | HTTP://* | Http://*)
		lower_scheme="http"
		rest="${origin#*://}"
		;;
	https://* | HTTPS://* | Https://*)
		lower_scheme="https"
		rest="${origin#*://}"
		;;
	*)
		echo "use an origin without credentials, path, query or fragment" >&2
		return 1
		;;
	esac

	rest="${rest%/}"
	if [[ -z "$rest" || "$rest" == */* ]]; then
		echo "use an origin without credentials, path, query or fragment" >&2
		return 1
	fi

	if [[ "$rest" == \[*\]* ]]; then
		host="${rest#\[}"
		host="${host%%\]*}"
		local after_bracket="${rest#*\]}"
		if [[ -n "$after_bracket" && ! "$after_bracket" =~ ^:[0-9]+$ ]]; then
			echo "use an origin without credentials, path, query or fragment" >&2
			return 1
		fi
	else
		host="${rest%%:*}"
		if [[ "$rest" == *:* ]]; then
			local port="${rest#*:}"
			if [[ ! "$port" =~ ^[0-9]+$ ]]; then
				echo "use an origin without credentials, path, query or fragment" >&2
				return 1
			fi
		fi
	fi

	if [[ -z "$host" ]]; then
		echo "use an origin without credentials, path, query or fragment" >&2
		return 1
	fi

	host="$(printf '%s' "$host" | tr '[:upper:]' '[:lower:]')"
	if [[ "$lower_scheme" != "https" && "$host" != "localhost" && "$host" != "127.0.0.1" && "$host" != "::1" ]]; then
		echo "HTTP smoke tests are limited to loopback" >&2
		return 1
	fi

	printf '%s\n' "${origin%/}"
}

hosted_pilot_probe() {
	local origin="$1"
	origin="$(hosted_pilot_validate_origin "$origin")"

	local workdir
	workdir="$(mktemp -d "${TMPDIR:-/tmp}/leptoskit-pilot-smoke-XXXXXX")"
	trap 'rm -rf -- "'"$workdir"'"; trap - RETURN' RETURN

	local checks_file="$workdir/checks.txt"
	: >"$checks_file"

	local spec path method expected_status expected_content csp loc ctype
	local specs=(
		"/healthz|GET|200|"
		"/|GET|200|One tree."
		"/console/|GET|200|bootstrap.js"
		"/docs/|GET|200|skribble.css"
		"/docs/guide/41-leptoskit-cloud.html|GET|200|LeptosKit Cloud"
		"/docs/_leptoskit/search.json|GET|200|"
		"/rive/rive.wasm|HEAD|200|"
		"/pkg/leptoskit_app_bg.wasm|HEAD|200|"
		"/docs/assets/fonts/skribble/SkribbleNotoSketch-Regular.woff2|HEAD|200|"
		"/docs/_leptoskit/generated/brand-mint.svg|GET|200|<svg"
		"/docs|GET|308|"
		"/console|GET|308|"
		"/docs/missing-pilot-probe.html|GET|404|"
		"/api/v1/account|GET|401|"
		"/api/v1/missing-pilot-probe|GET|401|"
	)

	for spec in "${specs[@]}"; do
		IFS='|' read -r path method expected_status expected_content <<<"$spec"
		hosted_pilot_request "$workdir" "$origin" "$path" "$method"

		if [[ "$HOSTED_PILOT_LAST_STATUS" != "$expected_status" ]]; then
			echo "${method} ${path}: expected ${expected_status}, got ${HOSTED_PILOT_LAST_STATUS}" >&2
			return 1
		fi

		if [[ -n "$expected_content" ]] && ! grep -qF -- "$expected_content" "$HOSTED_PILOT_LAST_BODY"; then
			echo "${path}: missing expected content" >&2
			return 1
		fi

		csp="$(hosted_pilot_header "$HOSTED_PILOT_LAST_HEADERS" "Content-Security-Policy")"
		if [[ "$csp" != *"script-src 'self'"* ]]; then
			echo "${path}: missing same-origin script policy" >&2
			return 1
		fi

		if [[ "$expected_status" == "308" ]]; then
			loc="$(hosted_pilot_header "$HOSTED_PILOT_LAST_HEADERS" "Location")"
			if [[ "$loc" != "${path}/" ]]; then
				echo "${path}: unexpected redirect" >&2
				return 1
			fi
		fi

		if [[ "$path" == *search.json ]]; then
			if ! jq -e '(type == "array" or type == "object" or type == "string") and (length > 0) or (type == "number" and . != 0) or (. == true)' \
				"$HOSTED_PILOT_LAST_BODY" >/dev/null 2>&1; then
				echo "documentation search is empty" >&2
				return 1
			fi
		fi

		if [[ "$path" == *.wasm ]]; then
			ctype="$(hosted_pilot_header "$HOSTED_PILOT_LAST_HEADERS" "Content-Type")"
			ctype="$(printf '%s' "${ctype%%;*}" | tr '[:upper:]' '[:lower:]' | tr -d '[:space:]')"
			if [[ "$ctype" != "application/wasm" ]]; then
				echo "${path}: incorrect Wasm media type" >&2
				return 1
			fi
		fi

		printf '%s %s: %s\n' "$method" "$path" "$expected_status" >>"$checks_file"
	done

	hosted_pilot_request "$workdir" "$origin" "/api/v1/webhooks/stripe" "POST" "{}"
	if [[ "$HOSTED_PILOT_LAST_STATUS" != "400" ]]; then
		echo "unsigned Stripe event: expected 400, got ${HOSTED_PILOT_LAST_STATUS}" >&2
		return 1
	fi
	printf 'unsigned Stripe event rejected\n' >>"$checks_file"

	jq -Rn --rawfile checks "$checks_file" '{
		public_surface: "passed",
		checks: ($checks | split("\n") | map(select(length > 0))),
		cloud_worker_acceptance: "pending",
		stripe_payment_acceptance: "pending"
	}'
}

main() {
	if [[ $# -ne 1 ]]; then
		echo "usage: hosted_pilot_smoke.sh <origin>" >&2
		exit 2
	fi
	hosted_pilot_probe "$1"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
	main "$@"
fi
