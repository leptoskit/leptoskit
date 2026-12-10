#!/usr/bin/env bash
# leptoskit-host-status-v1: read-only readiness checks; never return container environment or credentials.

set -euo pipefail

name="$1"
shift
services=("$@")

inspect_container() {
	docker inspect "$1" 2>/dev/null
}

accessory_ok() {
	local kind="$1"
	local info
	if ! info="$(inspect_container "${name}-${kind}")"; then
		return 1
	fi
	if ! jq -e '.[0].State.Running == true' <<<"$info" >/dev/null 2>&1; then
		return 1
	fi

	if [[ "$kind" == "cache" ]]; then
		local pong
		# shellcheck disable=SC2016
		pong="$(docker exec "${name}-cache" sh -c 'VALKEYCLI_AUTH="$VALKEY_PASSWORD" valkey-cli ping' 2>/dev/null | tr -d '[:space:]' || true)"
		[[ "$pong" == "PONG" ]]
		return $?
	fi

	if [[ "$kind" == "relay" ]]; then
		local address
		address="$(jq -r '([.[0].NetworkSettings.Networks[]?.IPAddress | select(type == "string" and length > 0)] | first) // empty' <<<"$info")"
		[[ -n "$address" ]] || return 1
		if command -v timeout >/dev/null 2>&1; then
			# shellcheck disable=SC2016
			timeout 5 bash -c 'exec 3<>"/dev/tcp/$1/4222" && IFS= read -r -t 5 line <&3 && [[ "$line" == "INFO "* ]]' _ "$address" 2>/dev/null
		else
			# shellcheck disable=SC2016
			bash -c 'exec 3<>"/dev/tcp/$1/4222" && IFS= read -r -t 5 line <&3 && [[ "$line" == "INFO "* ]]' _ "$address" 2>/dev/null
		fi
		return $?
	fi

	return 0
}

reports="[]"
while IFS= read -r container; do
	[[ -n "$container" ]] || continue
	info="$(inspect_container "$container")"
	cname="$(jq -r '.[0].Name | ltrimstr("/")' <<<"$info")"
	port="$(jq -r '([.[0].Config.Env[]? | select(startswith("LEPTOS_SITE_ADDR=")) | sub("^LEPTOS_SITE_ADDR="; "") | split(":") | last] | first) // "3000"' <<<"$info")"
	ready="false"
	while IFS= read -r address; do
		[[ -n "$address" ]] || continue
		code="$(curl -sS -o /dev/null -w '%{http_code}' --max-time 5 --connect-timeout 5 "http://${address}:${port}/readyz" 2>/dev/null || true)"
		if [[ "$code" == "200" ]]; then
			ready="true"
		fi
	done < <(jq -r '.[0].NetworkSettings.Networks[]?.IPAddress // empty' <<<"$info")
	reports="$(jq -nc --argjson r "$reports" --arg c "$cname" --argjson ready "$ready" '$r + [{container: $c, ready: $ready}]')"
done < <(docker ps -q --filter "label=service=${name}" --filter "label=role=web")

checks="{}"
for kind in tunnel "${services[@]+"${services[@]}"}"; do
	[[ -n "$kind" ]] || continue
	if accessory_ok "$kind"; then
		checks="$(jq -nc --argjson c "$checks" --arg k "$kind" '$c + {($k): true}')"
	else
		checks="$(jq -nc --argjson c "$checks" --arg k "$kind" '$c + {($k): false}')"
	fi
done

disk_used="$(df -Pk "/var/lib/leptoskit/${name}" | awk 'NR == 2 { if ($2 > 0) printf "%.16g", $3 / $2; else print "1" }')"

jq -nc \
	--argjson reports "$reports" \
	--argjson checks "$checks" \
	--argjson disk_used "$disk_used" \
	'{
		healthy: (($reports | length) > 0 and ($reports | all(.ready)) and ($checks | to_entries | all(.value)) and ($disk_used < 0.9)),
		application: $reports,
		services: $checks,
		disk_used_fraction: $disk_used
	}'
