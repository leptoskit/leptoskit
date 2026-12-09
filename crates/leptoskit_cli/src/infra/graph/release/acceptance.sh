#!/usr/bin/env bash
# Opt-in real Linux/SSH acceptance. Does not provision a machine or build tools.
#
# LK_GRAPH_SSH_ACCEPTANCE names a private JSON file:
# {"lk": "/absolute/built/lk", "project": "/absolute/project",
#  "first": [all release flags for v1], "second": [all release flags for v2],
#  "url": "https://docs.example.test/docs/", "first_body": "...", "second_body": "..."}
# Both bundles/independent pins, SSH host trust and Linux Caddy must already exist.

set -euo pipefail

if [[ -z "${LK_GRAPH_SSH_ACCEPTANCE:-}" ]]; then
	echo "SKIP: set LK_GRAPH_SSH_ACCEPTANCE to run real Linux/SSH acceptance"
	exit 0
fi

spec_file="$LK_GRAPH_SSH_ACCEPTANCE"
lk_bin="$(jq -r '.lk' "$spec_file")"
project_dir="$(jq -r '.project' "$spec_file")"
url="$(jq -r '.url' "$spec_file")"

run_release() {
	local action="$1"
	local key="$2"
	local args=()
	local item
	while IFS= read -r item; do
		args+=("$item")
	done < <(jq -r --arg k "$key" '.[$k][]' "$spec_file")

	local runner=()
	if command -v timeout >/dev/null 2>&1; then
		runner=(timeout 240)
	elif command -v gtimeout >/dev/null 2>&1; then
		runner=(gtimeout 240)
	fi

	(
		cd -- "$project_dir"
		"${runner[@]+"${runner[@]}"}" "$lk_bin" infra release "$action" "${args[@]}" >/dev/null 2>&1
	)
}

fetch_body() {
	curl -fsS --max-time 10 "$url"
}

for name in first second; do
	expected="$(jq -r --arg k "${name}_body" '.[$k]' "$spec_file")"
	run_release plan "$name"
	run_release apply "$name"
	actual="$(fetch_body)"
	if [[ "$actual" != "$expected" ]]; then
		echo "FAIL: ${name} body mismatch: expected '${expected}', got '${actual}'" >&2
		exit 1
	fi
	run_release status "$name"
done

run_release rollback first
expected_first="$(jq -r '.first_body' "$spec_file")"
actual_first="$(fetch_body)"
if [[ "$actual_first" != "$expected_first" ]]; then
	echo "FAIL: rollback body mismatch: expected '${expected_first}', got '${actual_first}'" >&2
	exit 1
fi

echo "PASS real release, status, and rollback"
