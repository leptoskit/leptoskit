#!/usr/bin/env bash
# Splits the mutants to test into jobs for .github/workflows/mutation-testing.yml.
#
# Reads EVENT, the workflow's event, and for a manual run PACKAGES and LIMIT.
# Writes `parts` to $GITHUB_OUTPUT: a JSON list with each job's name, its
# arguments for `mutation_testing`, and the minutes it may take.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# The mutants of one package that a pull request tests at most. Among the last
# 49 changes on main when this was written, the largest had 94.
pull_request_limit=100

part() {
	jq --null-input --compact-output \
		--arg name "$1" --arg arguments "$2" --argjson minutes "$3" \
		'{name: $name, arguments: $arguments, minutes: $minutes}'
}

changed_lines() {
	local arguments="changed --base HEAD^1 --limit $pull_request_limit"
	# shellcheck disable=SC2086 # The arguments hold no spaces of their own.
	cargo run --locked --package mutation_testing -- $arguments --list >&2
	local planned
	planned="$(jq '[.packages[] | select(.skipped == null) | .planned] | add // 0' target/mutants/plan.json)"
	if [ "$planned" -gt 0 ]; then
		part "changed lines" "$arguments" 45
	else
		cargo run --locked --package mutation_testing -- \
			report target/mutants --markdown "$GITHUB_STEP_SUMMARY" >&2
	fi
}

named_packages() {
	local package limit=""
	if [ -n "${LIMIT:-}" ]; then limit=" --limit $LIMIT"; fi
	for package in $PACKAGES; do
		part "$package" "package $package$limit" 300
	done
}

weekly_packages() {
	local package shards index
	while read -r package shards; do
		for ((index = 0; index < shards; index++)); do
			part "$package ($((index + 1)) of $shards)" "package $package --shard $index/$shards" 300
		done
	done < <(grep -v '^#' setup/mutation_testing/weekly_packages.txt)
}

if [ "$EVENT" = pull_request ]; then
	parts="$(changed_lines)"
elif [ "$EVENT" = push ]; then
	parts="$(
		part core "package leptoskit_yoga leptoskit_wire leptoskit_reactive leptoskit_config leptoskit_codepush leptoskit_db_schema leptoskit_router leptoskit_query leptoskit_l10n leptoskit_form --limit 8" 60
		part data "package leptoskit_db leptoskit_auth leptoskit_idp --limit 8" 75
		part server "package leptoskit_rpc leptoskit_mcp leptoskit_notifications leptoskit_cloud_platform leptoskit_cloud_worker leptoskit_cloud --limit 8" 90
		part interface "package leptoskit_native leptoskit_web leptoskit_agent_ui leptoskit_wasm leptoskit_bridge leptoskit_bridge_ffi leptoskit_tui --limit 8" 75
	)"
elif [ -n "${PACKAGES:-}" ]; then
	parts="$(named_packages)"
else
	parts="$(weekly_packages)"
fi

echo "parts=$(jq --slurp --compact-output . <<<"$parts")" | tee -a "$GITHUB_OUTPUT"
