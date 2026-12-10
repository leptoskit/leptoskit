#!/usr/bin/env bash
# leptoskit-current-release-readiness-v1: observe one existing container.

set -euo pipefail

fail() {
	echo "current release readiness or configuration differs" >&2
	exit 1
}

run_timeout() {
	local secs="$1"
	shift
	if command -v timeout >/dev/null 2>&1; then
		timeout "$secs" "$@"
	elif command -v gtimeout >/dev/null 2>&1; then
		gtimeout "$secs" "$@"
	else
		"$@"
	fi
}

req_json="$(cat)"

# Validate request structure and extract non-secret fields without exposing
# secrets in process arguments.
meta="$(
	jq -er '
		(.container | type == "string" and length > 0 and (startswith("-") | not))
		and (.service | type == "string")
		and (.port | type == "number" and floor == . and . >= 1 and . <= 65535)
		and (.environment | type == "object")
		| if . then "ok" else error("invalid request") end
	' <<<"$req_json" 2>/dev/null || echo "INVALID"
)"
[[ "$meta" == "ok" ]] || fail

container="$(jq -r '.container' <<<"$req_json")"
service="$(jq -r '.service' <<<"$req_json")"
port="$(jq -r '.port' <<<"$req_json")"

active_out="$(run_timeout 10 docker ps --filter "label=service=${service}" --filter "label=role=web" --format '{{.Names}}' 2>/dev/null)" || fail
if [[ "$active_out" != "$container" ]]; then
	fail
fi

records_json="$(run_timeout 10 docker inspect "$container" 2>/dev/null)" || fail

# Verify state, exact environment match, and strict IPv4 address via stdin so
# container secrets never appear in argv or error output.
address="$(
	{
		printf '%s\n' "$req_json"
		printf '%s\n' "$records_json"
	} | jq -rs '
		.[0] as $req
		| .[1] as $records
		| if ($records | type != "array" or length != 1) then error("count") else . end
		| $records[0] as $rec
		| if $rec.Name != ("/" + $req.container) then error("name") else . end
		| if $rec.State.Running != true then error("running") else . end
		| if (($rec.State.Restarting // false) != false) then error("restarting") else . end
		| (
			($rec.Config.Env // [])
			| map(
				if type != "string" then error("env") else . end
				| (index("=")) as $i
				| if $i == null then error("env") else {key: .[:$i], value: .[$i + 1:]} end
			)
			| from_entries
		) as $env
		| if ($req.environment | to_entries | all($env[.key] == .value)) then . else error("env_mismatch") end
		| ($rec.NetworkSettings.Networks.kamal.IPAddress // "") as $ip
		| if ($ip | type == "string" and test("^(0|[1-9][0-9]{0,2})\\.(0|[1-9][0-9]{0,2})\\.(0|[1-9][0-9]{0,2})\\.(0|[1-9][0-9]{0,2})$")) then . else error("ip") end
		| ($ip | split(".") | map(tonumber)) as $octets
		| if ($octets | all(. >= 0 and . <= 255)) then $ip else error("ip_range") end
	' 2>/dev/null
)" || fail
[[ -n "$address" ]] || fail

http_code="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 5 --connect-timeout 5 "http://${address}:${port}/readyz" 2>/dev/null)" || fail
[[ "$http_code" == "200" ]] || fail

printf '{"ready": true}\n'
