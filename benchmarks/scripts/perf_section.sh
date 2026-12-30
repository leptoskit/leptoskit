#!/usr/bin/env bash
# Writes one suite's part of the performance check: compares
# `target/perf/base.json` with `target/perf/head.json` (or reports head
# alone when the base predates the benchmark), saves the table to
# `target/perf/section.md`, writes structured metadata to
# `target/perf/summary.json`, appends to the job summary, and sets:
# - `status`: compare.ts's raw status (0 clean, 1 incomplete, 2 perf regression, 3 gate failure)
# - `exit_code`: workflow exit code (advisory by default for status=2 so PRs
#   can still be merged with visually obvious regression callouts unless
#   `LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true`)
#
# Usage: perf_section.sh <title> [suite_id]
set -uo pipefail

title="$1"
suite="${2:-$1}"
dir=target/perf
section="$dir/section.md"
summary_json="$dir/summary.json"
output="${GITHUB_OUTPUT:-/dev/null}"
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
mkdir -p "$dir"

if [ -f "$dir/head.json" ] && [ -f "$dir/base.json" ]; then
	sections=(--pair "Base against head|$dir/base.json|$dir/head.json")
elif [ -f "$dir/head.json" ]; then
	sections=(--single "Head|$dir/head.json")
else
	printf '## %s\n\n> ⚠️ nothing was measured: the benchmark did not finish. See the job log.\n' "$title" >"$section"
	printf '{"suite":%s,"title":%s,"status":"incomplete","totalMetrics":0,"missing":["head"],"gateFailures":[],"regressions":[],"warnings":[],"improvements":[],"bandwidthHighlights":[]}\n' \
		"$(printf '%s' "$suite" | jq -Rs .)" \
		"$(printf '%s' "$title" | jq -Rs .)" >"$summary_json"
	cat "$section" >>"$summary"
	echo "status=1" >>"$output"
	echo "exit_code=1" >>"$output"
	exit 0
fi

deno run -A benchmarks/scripts/compare.ts \
	--heading "$title" \
	--suite "$suite" \
	--summary-json "$summary_json" \
	"${sections[@]}" \
	--output "$section"
status=$?
cat "$section" >>"$summary"
echo "status=$status" >>"$output"

# Advisory-by-default for performance regressions (status 2): surface loudly in
# the PR comment and job annotations without blocking merge unless the repo
# explicitly opts into strict blocking via LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS=true.
if [ "$status" -eq 2 ] && [ "${LEPTOSKIT_FAIL_ON_BENCH_REGRESSIONS:-false}" != "true" ]; then
	echo "exit_code=0" >>"$output"
else
	echo "exit_code=$status" >>"$output"
fi
