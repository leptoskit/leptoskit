#!/usr/bin/env bash
# Writes one platform's part of the performance check: compares
# `target/perf/base.json` with `target/perf/head.json` (or reports head
# alone when the base predates the benchmark), saves the table to
# `target/perf/section.md` and the job summary, and sets the `status` step
# output to compare.ts's exit code: 0 clean, 1 incomplete, 2 regressed.
#
# Usage: perf_section.sh <title>
set -uo pipefail

title="$1"
dir=target/perf
section="$dir/section.md"
output="${GITHUB_OUTPUT:-/dev/null}"
summary="${GITHUB_STEP_SUMMARY:-/dev/null}"
mkdir -p "$dir"

if [ -f "$dir/head.json" ] && [ -f "$dir/base.json" ]; then
	sections=(--pair "Base against head|$dir/base.json|$dir/head.json")
elif [ -f "$dir/head.json" ]; then
	sections=(--single "Head|$dir/head.json")
else
	printf '## %s\n\n> ⚠️ nothing was measured: the benchmark did not finish. See the job log.\n' "$title" >"$section"
	cat "$section" >>"$summary"
	echo "status=1" >>"$output"
	exit 0
fi

deno run -A benchmarks/scripts/compare.ts --heading "$title" "${sections[@]}" --output "$section"
status=$?
cat "$section" >>"$summary"
echo "status=$status" >>"$output"
