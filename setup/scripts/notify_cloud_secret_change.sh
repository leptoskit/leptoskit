#!/usr/bin/env bash
# Send a private TLS SMTP audit notification when Cloud runtime env vars change.
#
# Reads credentials and non-secret event metadata exclusively from mode-0600 JSON
# files (never CLI arguments or environment variables), enforces strict TLS
# (`smtps://` or `smtp://` with `tls=required`), validates all changed env var
# names against the fixed allowlist, and never prints credentials, hostnames, or
# secret values to stdout or stderr.
#
# Modes:
#   notify_cloud_secret_change.sh <auth-json> <event-json>
#       Send the alert email over strict TLS SMTP.
#   notify_cloud_secret_change.sh <auth-json> <event-json> --render-only
#       Validate auth + event and print only non-secret Subject + Body.
#   notify_cloud_secret_change.sh <auth-json> --verify-connectivity
#       Verify TCP connect, strict TLS, EHLO, AUTH (when credentials exist),
#       NOOP, and QUIT without sending any email (never invokes MAIL FROM,
#       RCPT TO, or DATA).

set -euo pipefail

WORK_DIR=""

cleanup() {
	if [[ -n "$WORK_DIR" && -d "$WORK_DIR" ]]; then
		rm -rf -- "$WORK_DIR"
	fi
}
trap cleanup EXIT

fail() {
	echo "notify_cloud_secret_change: $1" >&2
	exit 1
}

file_mode() {
	stat -c '%a' "$1" 2>/dev/null || stat -f '%Lp' "$1" 2>/dev/null
}

check_json_file() {
	local path="$1"
	local label="$2"
	local require_0600="$3"

	local mode=""
	if [[ ! -e "$path" ]] || ! mode="$(file_mode "$path")" || [[ -z "$mode" ]]; then
		fail "cannot stat ${label} file"
	fi

	if [[ "$require_0600" == "1" && "$mode" != "600" ]]; then
		fail "${label} file must have mode 0600"
	fi

	if ! jq -e 'type == "object"' "$path" >/dev/null 2>&1; then
		if ! jq -e '.' "$path" >/dev/null 2>&1; then
			fail "cannot parse ${label} JSON"
		fi
		fail "${label} payload must be a JSON object"
	fi
}

read_single_line_field() {
	local file="$1"
	local field="$2"
	local label="$3"
	local allow_empty="${4:-0}"
	local default_val="${5-}"
	local has_default="${6:-0}"

	local kind

	if ! kind="$(jq -r --arg k "$field" 'if has($k) then (.[$k] | type) else "absent" end' "$file" 2>/dev/null)"; then
		fail "cannot parse JSON"
	fi

	local value=""
	if [[ "$kind" == "absent" ]]; then
		if [[ "$has_default" == "1" ]]; then
			value="$default_val"
		else
			fail "${label} must be a string"
		fi
	elif [[ "$kind" != "string" ]]; then
		fail "${label} must be a string"
	else
		value="$(jq -r --arg k "$field" '.[$k]' "$file")"
	fi

	if [[ "$allow_empty" != "1" && -z "$value" ]]; then
		fail "${label} is required"
	fi

	if [[ "$value" == *$'\n'* || "$value" == *$'\r'* ]]; then
		fail "${label} must be a single line"
	fi
	printf '%s' "$value"
}

SMTP_SCHEME=""
SMTP_PORT=""
SMTP_TRANSPORT=""
SMTP_CURL_URL=""

parse_smtp_url() {
	local raw_url="$1"

	if [[ "$raw_url" =~ [[:space:]] ]]; then
		fail "smtp-url must not contain whitespace"
	fi

	local scheme_raw rest

	if [[ "$raw_url" != *"://"* ]]; then
		fail "smtp-url must use smtps:// or smtp://...?tls=required"
	fi
	scheme_raw="${raw_url%%://*}"
	rest="${raw_url#*://}"
	SMTP_SCHEME="$(printf '%s' "$scheme_raw" | tr '[:upper:]' '[:lower:]')"

	if [[ "$SMTP_SCHEME" != "smtps" && "$SMTP_SCHEME" != "smtp" ]]; then
		fail "smtp-url must use smtps:// or smtp://...?tls=required"
	fi

	# Strip fragment if present
	rest="${rest%%#*}"

	# Split query
	local before_query="$rest" query=""
	if [[ "$rest" == *"?"* ]]; then
		before_query="${rest%%\?*}"
		query="${rest#*\?}"
	fi

	# Split authority and path
	local authority="$before_query" path=""
	if [[ "$before_query" == *"/"* ]]; then
		authority="${before_query%%/*}"
		path="/${before_query#*/}"
	fi

	# Split userinfo and hostport on last '@'
	local userinfo="" has_userinfo=0 hostport="$authority"
	if [[ "$authority" == *"@"* ]]; then
		has_userinfo=1
		userinfo="${authority%@*}"
		hostport="${authority##*@}"
	fi

	# Parse host and port (supporting bracketed IPv6)
	local host="" port_str="" has_brackets=0
	if [[ "$hostport" == \[* ]]; then
		if [[ "$hostport" != *\]* ]]; then
			fail "smtp-url is malformed"
		fi
		has_brackets=1
		host="${hostport#\[}"
		host="${host%%\]*}"
		local after_b="${hostport#*\]}"
		if [[ -z "$host" || "$host" == *"["* ]]; then
			fail "smtp-url is malformed"
		fi

		if [[ -n "$after_b" ]]; then
			if [[ "$after_b" != :* ]]; then
				fail "smtp-url is malformed"
			fi
			port_str="${after_b#:}"
		fi
	else

		if [[ "$hostport" == *"["* || "$hostport" == *"]"* ]]; then
			fail "smtp-url is malformed"
		fi

		if [[ "$hostport" == *:* ]]; then
			host="${hostport%%:*}"
			port_str="${hostport#*:}"
		else
			host="$hostport"
		fi
	fi

	if [[ -z "$host" ]]; then
		fail "smtp-url is missing a hostname"
	fi

	if [[ "$SMTP_SCHEME" == "smtp" ]]; then
		local has_tls_required=0 pair
		local IFS='&'

		for pair in $query; do
			if [[ "$pair" == "tls=required" ]]; then
				has_tls_required=1
				break
			fi
		done

		if [[ "$has_tls_required" -ne 1 ]]; then
			fail "smtp:// transport must set tls=required"
		fi
	fi

	if [[ -n "$port_str" ]]; then
		if [[ ! "$port_str" =~ ^[0-9]+$ ]] || [[ "$((10#$port_str))" -gt 65535 ]]; then
			fail "smtp-url contains an invalid port"
		fi
		SMTP_PORT="$((10#$port_str))"
	elif [[ "$SMTP_SCHEME" == "smtps" ]]; then
		SMTP_PORT="465"
	else
		SMTP_PORT="587"
	fi

	local ehlo_name="${path#/}"

	while [[ "$ehlo_name" == /* ]]; do
		ehlo_name="${ehlo_name#/}"
	done

	if [[ -n "$ehlo_name" ]]; then
		if [[ "$ehlo_name" == *"/"* || "$ehlo_name" =~ [[:space:]] ]]; then
			fail "smtp-url contains an invalid EHLO path"
		fi
	fi

	# Build clean curl URL without query string; include userinfo only when BOTH user and password exist
	local auth_prefix=""
	if [[ "$has_userinfo" -eq 1 && "$userinfo" == *:* ]]; then
		auth_prefix="${userinfo}@"
	fi
	local host_part="$host"
	if [[ "$has_brackets" -eq 1 ]]; then
		host_part="[${host}]"
	fi
	local ehlo_suffix=""
	if [[ -n "$ehlo_name" ]]; then
		ehlo_suffix="/${ehlo_name}"
	fi

	SMTP_CURL_URL="${SMTP_SCHEME}://${auth_prefix}${host_part}:${SMTP_PORT}${ehlo_suffix}"
	if [[ "$SMTP_SCHEME" == "smtps" ]]; then
		SMTP_TRANSPORT="scheme=smtps, port=${SMTP_PORT}"
	else
		SMTP_TRANSPORT="scheme=smtp+starttls, port=${SMTP_PORT}"
	fi
}

extract_envelope_address() {
	local raw="$1"
	if [[ "$raw" == *"<"*">"* ]]; then
		local inner="${raw#*<}"
		printf '%s' "${inner%%>*}"
	else
		printf '%s' "$raw"
	fi
}

MSG_SUBJECT=""
MSG_BODY=""

build_message() {
	local event_file="$1"

	local vars_csv=""
	if ! vars_csv="$(jq -er '
		def allowed: [
			"LEPTOSKIT_CLOUD_AUTH_KEYS",
			"LEPTOSKIT_CLOUD_VAULT_KEYS",
			"LEPTOSKIT_CLOUD_SMTP_URL",
			"LEPTOSKIT_CLOUD_MAIL_FROM",
			"LEPTOSKIT_CLOUD_S3_ACCESS_KEY_ID",
			"LEPTOSKIT_CLOUD_S3_SECRET_ACCESS_KEY"
		];
		if (.changed_env_vars | type) != "array" or (.changed_env_vars | length) == 0 then
			error("empty")
		elif any(.changed_env_vars[]; (type != "string") or ((. as $v | allowed | index($v)) == null)) then
			error("unexpected")
		else
			reduce .changed_env_vars[] as $v ([]; if index($v) then . else . + [$v] end)
			| join(", ")
		end
	' "$event_file" 2>&1)"; then
		if [[ "$vars_csv" == *"empty"* ]]; then
			fail "changed_env_vars must be a non-empty list"
		fi
		fail "changed_env_vars contains an unexpected variable name"
	fi

	local source origin release_tag trigger actor run_url timestamp control_rv hot_s3_rv
	source="$(read_single_line_field "$event_file" "source" "source" 0 "cloud-sync" 1)"
	origin="$(read_single_line_field "$event_file" "control_origin" "control_origin" 1 "" 1)"
	release_tag="$(read_single_line_field "$event_file" "release_tag" "release_tag" 1 "" 1)"
	trigger="$(read_single_line_field "$event_file" "trigger" "trigger" 1 "" 1)"
	actor="$(read_single_line_field "$event_file" "actor" "actor" 1 "" 1)"
	run_url="$(read_single_line_field "$event_file" "run_url" "run_url" 1 "" 1)"
	timestamp="$(read_single_line_field "$event_file" "timestamp" "timestamp" 1 "" 1)"
	control_rv="$(read_single_line_field "$event_file" "control_secret_rv" "control_secret_rv" 1 "" 1)"
	hot_s3_rv="$(read_single_line_field "$event_file" "hot_s3_secret_rv" "hot_s3_secret_rv" 1 "" 1)"

	if [[ -n "$run_url" && "$run_url" != https://* ]]; then
		fail "run_url must use https://"
	fi

	MSG_SUBJECT="[LeptosKit Cloud] Production runtime secrets updated (${vars_csv})"

	local body
	body="LeptosKit Cloud production runtime environment variables were updated from 1Password.

Changed env vars:     ${vars_csv}
Source workflow:      ${source}"
	[[ -n "$timestamp" ]] && body="${body}
Timestamp (UTC):      ${timestamp}"
	[[ -n "$origin" ]] && body="${body}
Control origin:       ${origin}"
	[[ -n "$release_tag" ]] && body="${body}
Release tag:          ${release_tag}"
	[[ -n "$trigger" ]] && body="${body}
Trigger:              ${trigger}"
	[[ -n "$actor" ]] && body="${body}
Actor:                ${actor}"
	[[ -n "$control_rv" ]] && body="${body}
Control Secret RV:    ${control_rv}"
	[[ -n "$hot_s3_rv" ]] && body="${body}
Hot S3 Secret RV:     ${hot_s3_rv}"
	[[ -n "$run_url" ]] && body="${body}
Workflow run:         ${run_url}"
	body="${body}

No secret values are included in this message.
If you did not make this change in 1Password vault 'LeptosKit',
inspect the 1Password activity log and rotate the affected credentials immediately."

	MSG_BODY="$body"
}

map_curl_smtp_error() {
	local rc="$1"
	local operation="$2"
	local trace_file="$3"
	local transport="$SMTP_TRANSPORT"

	local code=""
	if [[ "$rc" -eq 67 ]]; then
		code="$(awk '/Authentication failed:/ { for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]{3}$/) { c = $i } } END { print c }' "$trace_file" 2>/dev/null || true)"

		if [[ -z "$code" ]]; then
			code="$(awk '/^< [0-9]{3}/ { c = $2 } END { print c }' "$trace_file" 2>/dev/null || true)"
		fi
		fail "SMTP server rejected authentication credentials (${transport}, code=${code:-535})"
	fi

	if [[ "$rc" -eq 60 ]]; then
		fail "TLS handshake failed while connecting to SMTP server (${transport}, error=SSLCertVerificationError)"
	fi

	case "$rc" in
	35 | 51 | 58 | 59 | 64 | 66 | 77 | 80 | 83 | 90 | 91)
		fail "TLS handshake failed while connecting to SMTP server (${transport}, error=SSLError)"
		;;
	esac

	if [[ "$rc" -eq 55 ]]; then
		if grep -q "MAIL failed:" "$trace_file" 2>/dev/null; then
			fail "SMTP server refused the configured mail-from sender (${transport})"
		fi

		if grep -q "RCPT failed:" "$trace_file" 2>/dev/null; then
			fail "SMTP server refused the alert recipient address (${transport})"
		fi
	fi

	if grep -q "Command failed:" "$trace_file" 2>/dev/null; then
		code="$(awk '/Command failed:/ { for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]{3}$/) { c = $i } } END { print c }' "$trace_file" 2>/dev/null || true)"

		if [[ "$operation" == "verify" ]]; then
			fail "SMTP server rejected NOOP during preflight (${transport}, code=${code:-500})"
		fi
		fail "SMTP server returned unexpected response (${transport}, error=SMTPResponseException, code=${code:-500})"
	fi

	if grep -q "EHLO" "$trace_file" 2>/dev/null && grep -qE '^< [45][0-9]{2}' "$trace_file" 2>/dev/null; then
		code="$(awk '/^< [45][0-9]{2}/ { c = $2 } END { print c }' "$trace_file" 2>/dev/null || true)"
		fail "SMTP server rejected EHLO (${transport}, code=${code:-500})"
	fi

	local err_name="OSError"
	if [[ "$rc" -eq 7 ]] && grep -qi "Connection refused" "$trace_file" 2>/dev/null; then
		err_name="ConnectionRefusedError"
	elif [[ "$rc" -eq 28 ]]; then
		err_name="TimeoutError"
	elif [[ "$rc" -eq 6 ]]; then
		err_name="gaierror"
	fi

	if [[ "$operation" == "verify" ]]; then
		fail "SMTP connectivity preflight failed (${transport}, error=${err_name})"
	fi
	fail "failed to deliver alert email (${transport}, error=${err_name})"
}

run_smtp_operation() {
	local smtp_url="$1"
	local operation="$2"
	local mail_from="${3-}"
	local recipient="${4-}"

	parse_smtp_url "$smtp_url"

	umask 077
	WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/lk-notify-XXXXXX")"
	chmod 700 "$WORK_DIR"
	local cfg_file="$WORK_DIR/curl.cfg"
	local trace_file="$WORK_DIR/curl.trace"
	local msg_file="$WORK_DIR/message.eml"

	{
		printf 'silent\n'
		printf 'show-error\n'
		printf 'verbose\n'
		printf 'connect-timeout = 15\n'
		printf 'max-time = 15\n'
		printf 'url = %s\n' "$(jq -Rn --arg v "$SMTP_CURL_URL" '$v')"

		if [[ "$SMTP_SCHEME" == "smtps" ]]; then
			printf 'proto = "=smtps"\n'
		else
			printf 'proto = "=smtp"\n'
			printf 'ssl-reqd\n'
		fi
		local ca_file="${SSL_CERT_FILE:-${NIX_SSL_CERT_FILE:-}}"
		if [[ -n "$ca_file" ]]; then
			printf 'cacert = %s\n' "$(jq -Rn --arg v "$ca_file" '$v')"
		fi

		if [[ -n "${SSL_CERT_DIR:-}" ]]; then
			printf 'capath = %s\n' "$(jq -Rn --arg v "$SSL_CERT_DIR" '$v')"
		fi

		if [[ "$operation" == "verify" ]]; then
			printf 'request = "NOOP"\n'
		else
			local envelope_from
			envelope_from="$(extract_envelope_address "$mail_from")"
			{
				printf 'From: %s\n' "$mail_from"
				printf 'To: %s\n' "$recipient"
				printf 'Subject: %s\n' "$MSG_SUBJECT"
				printf 'Auto-Submitted: auto-generated\n'
				printf 'MIME-Version: 1.0\n'
				printf 'Content-Type: text/plain; charset="utf-8"\n'
				printf '\n'
				printf '%s\n' "$MSG_BODY"
			} >"$msg_file"
			chmod 600 "$msg_file"
			printf 'crlf\n'
			printf 'mail-from = %s\n' "$(jq -Rn --arg v "$envelope_from" '$v')"
			printf 'mail-rcpt = %s\n' "$(jq -Rn --arg v "$recipient" '$v')"
			printf 'upload-file = %s\n' "$(jq -Rn --arg v "$msg_file" '$v')"
		fi
	} >"$cfg_file"
	chmod 600 "$cfg_file"

	local rc=0
	curl --config "$cfg_file" >/dev/null 2>"$trace_file" || rc=$?

	if [[ "$rc" -ne 0 ]]; then
		map_curl_smtp_error "$rc" "$operation" "$trace_file"
	fi
}

main() {
	if [[ $# -eq 2 && "$2" == "--verify-connectivity" ]]; then
		check_json_file "$1" "auth" 1
		local smtp_url
		smtp_url="$(read_single_line_field "$1" "smtp_url" "smtp_url" 0)"
		read_single_line_field "$1" "mail_from" "mail_from" 0 >/dev/null
		run_smtp_operation "$smtp_url" "verify"
		echo "PASS verified TLS SMTP connectivity and auth (${SMTP_TRANSPORT}; zero email sent)"
		return 0
	fi

	if [[ $# -lt 2 || $# -gt 3 ]] || [[ $# -eq 3 && "$3" != "--render-only" ]]; then
		fail "usage: notify_cloud_secret_change.sh <auth-json> <event-json> [--render-only] | <auth-json> --verify-connectivity"
	fi

	check_json_file "$1" "auth" 1
	check_json_file "$2" "event" 0

	local smtp_url mail_from recipient
	smtp_url="$(read_single_line_field "$1" "smtp_url" "smtp_url" 0)"
	mail_from="$(read_single_line_field "$1" "mail_from" "mail_from" 0)"
	recipient="$(read_single_line_field "$2" "recipient" "recipient" 0)"
	if [[ ! "$recipient" =~ ^[^@[:space:]\<\>]+@[^@[:space:]\<\>]+\.[^@[:space:]\<\>]+$ ]]; then
		fail "recipient must be a bare email address"
	fi

	# Always validate SMTP transport security even in --render-only mode.
	parse_smtp_url "$smtp_url"
	build_message "$2"

	if [[ $# -eq 3 && "$3" == "--render-only" ]]; then
		printf 'Subject: %s\n' "$MSG_SUBJECT"
		printf '%s\n' "$MSG_BODY"
		return 0
	fi

	run_smtp_operation "$smtp_url" "send" "$mail_from" "$recipient"
	echo "PASS delivered runtime secret change alert via TLS SMTP (${SMTP_TRANSPORT})"
}

main "$@"
